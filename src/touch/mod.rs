//! Touch adapter: translates touches into the input the game already understands.
//!
//! * One finger behaves like the left button (tap = click, drag = drag; in 3D views a plain
//!   drag orbits). Two fingers behave like the right button and the pinch ratio becomes a
//!   continuous wheel value, so the existing zoom code is reused unchanged.
//! * While a robot is being driven, the on-screen control surface (see [`controls`]) owns the
//!   fingers that start on a widget and presses the very keys the robot is bound to.
//!
//! Uses only Bevy's `TouchInput`, so it is platform independent; only its registration is
//! platform specific.
mod controls;
mod drive;
mod keys;

use bevy::{
    input::{
        ButtonState, InputSystems,
        mouse::{MouseButtonInput, MouseScrollUnit, MouseWheel},
        touch::{TouchInput, TouchPhase},
    },
    prelude::*,
};
use controls::{Owner, Surface};
use std::collections::BTreeMap;

pub(crate) use controls::{analog, demand};

/// Wheel units per unit of relative pinch change; tuned for the workshop camera distance (~4).
const PINCH_WHEEL_GAIN: f32 = 20.0;

pub struct TouchPlugin;

impl Plugin for TouchPlugin {
    fn build(&self, app: &mut App) {
        // A finger is slower and less precise than a mouse: wider double-tap time and distance.
        // Phones have few fast cores and expensive thread wake-ups: with 3-4 fixed steps per frame
        // the multi-threaded executor spent ~10x more time synchronising than running systems
        // (3 fps -> 40 fps measured on a Pixel 10). Render keeps its own threads.
        macro_rules! single {
            ($($label:expr),*) => {$(
                app.edit_schedule($label, |s| {
                    s.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
                });
            )*};
        }
        single!(
            First,
            PreUpdate,
            Update,
            PostUpdate,
            Last,
            FixedFirst,
            FixedPreUpdate,
            FixedUpdate,
            FixedPostUpdate,
            FixedLast
        );
        // The render world has the same thread-wake cost: one thread there too (47 -> 72 fps).
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.edit_schedule(bevy::render::Render, |s| {
                s.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
            });
        }
        // A hitching phone must slow the simulation down, not chase real time with dozens of
        // steps per frame (each one makes the next frame longer still).
        app.world_mut()
            .resource_mut::<Time<Virtual>>()
            .set_max_delta(std::time::Duration::from_millis(50));
        app.insert_resource(crate::legacy_ui::DoubleClickTuning {
            interval_scale: 1.8,
            slop_scale: 6.0,
        })
        .init_resource::<TouchState>()
        .init_resource::<Surface>()
        .add_systems(Startup, controls::configure)
        .add_systems(
            PreUpdate,
            (
                network_demand,
                controls::sync,
                translate,
                drive::update,
                emit_keys,
                back_is_escape,
            )
                .chain()
                .before(InputSystems),
        )
        .add_systems(PostUpdate, (controls::draw, drive::draw, badge))
        .add_systems(
            PostUpdate,
            controls::switches::update
                .after(controls::draw)
                .before(bevy::ui::UiSystems::Prepare),
        )
        .add_systems(First, |mut t: ResMut<FrameStart>| {
            t.0 = Some(std::time::Instant::now())
        })
        .init_resource::<FrameStart>()
        .add_systems(FixedFirst, || {
            STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        })
        .add_systems(Last, perf_log)
        .add_systems(Update, (follow_settings, soft_keyboard))
        .add_systems(PostUpdate, text_strip);
    }
}

#[derive(Resource, Default)]
struct TouchState {
    /// Fingers that drive the emulated mouse.
    fingers: BTreeMap<u64, Vec2>,
    owners: BTreeMap<u64, Owner>,
    held: Option<MouseButton>,
    pinch: Option<f32>,
    two: TwoFinger,
    pointer: Pointer,
    /// Last emulated cursor position (window px), so the next relative drag continues from it.
    cursor: Option<Vec2>,
    /// Two fingers were used in this gesture: stay quiet until every finger is lifted.
    quiet: bool,
}

/// How the single finger moves the emulated cursor.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Pointer {
    #[default]
    Idle,
    /// The cursor jumps to the finger (buttons, menus, camera orbit).
    Absolute(u64),
    /// Placing a part: the finger moves the cursor by its own displacement, like a trackpad,
    /// so the part never jumps under the finger.
    Relative {
        finger: u64,
        last: Vec2,
        cursor: Vec2,
        /// Where and when the finger went down, to tell a tap from a drag.
        start: Vec2,
        at: f32,
    },
}

/// A finger that moved less than this (logical px) and lifted within [`TAP_SECONDS`] tapped.
const TAP_SLOP_PX: f32 = 12.0;
const TAP_SECONDS: f32 = 0.4;

/// The window-space point of a completed single-finger tap in the placement view, if any.
fn finished_tap(pointer: Pointer, quiet: bool, now: f32) -> Option<Vec2> {
    match pointer {
        Pointer::Relative {
            last, start, at, ..
        } if !quiet && start.distance(last) < TAP_SLOP_PX && now - at < TAP_SECONDS => Some(last),
        _ => None,
    }
}

/// Two fingers while a part is placed. The gesture the user starts explicitly decides the mode:
/// twisting the pair rotates the part, moving the pair up/down changes its height. The mode is
/// chosen once per gesture and never mixes; the other axes stay frozen.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Two {
    #[default]
    None,
    Undecided,
    Rotate,
    Height,
}

#[derive(Default)]
struct TwoFinger {
    mode: Two,
    angle0: f32,
    centroid0: Vec2,
    last_angle: f32,
    last_y: f32,
}

/// Finger travel (logical px, measured at the fingertips) that starts a two-finger mode.
const MODE_START_PX: f32 = 12.0;

/// Scenes spawn their own camera and sun with desktop-grade MSAA and shadows, after the settings
/// were applied once; on a phone that costs several seconds per frame. New ones follow the settings.
fn follow_settings(
    settings: Res<crate::settings::EngineSettings>,
    mut cameras: Query<&mut Msaa, Added<Camera3d>>,
    mut lights: Query<&mut DirectionalLight, Added<DirectionalLight>>,
) {
    for mut msaa in &mut cameras {
        *msaa = settings.anti_aliasing();
    }
    for mut light in &mut lights {
        light.shadow_maps_enabled = settings.shadows;
    }
}

/// Temporary diagnostics: frame statistics in the log and a runtime overlay variant switch.
static STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Resource, Default)]
struct FrameStart(Option<std::time::Instant>);

fn perf_log(
    time: Res<Time<Real>>,
    start: Res<FrameStart>,
    mut window: Local<(f32, u32, f32)>,
    mut busy: Local<f32>,
) {
    *busy += start.0.map_or(0.0, |s| s.elapsed().as_secs_f32());
    let (since, frames, worst) = &mut *window;
    *frames += 1;
    *worst = worst.max(time.delta_secs());
    *since += time.delta_secs();
    if *since < 2.0 {
        return;
    }
    info!(
        "ra2 perf: {:.1} fps, worst frame {:.0} ms, main-thread work {:.0} ms/frame, {:.1} physics steps/frame, {:.1} ui repaints/frame",
        *frames as f32 / *since,
        *worst * 1000.0,
        *busy / *frames as f32 * 1000.0,
        STEPS.swap(0, std::sync::atomic::Ordering::Relaxed) as f32 / *frames as f32,
        crate::legacy_ui::PAINTS.swap(0, std::sync::atomic::Ordering::Relaxed) as f32
            / *frames as f32
    );
    *busy = 0.0;
    *window = (0.0, 0, 0.0);
}

/// Presses and releases the keys implied by held widgets and the drive stick.
fn emit_keys(
    mut surface: ResMut<Surface>,
    windows: Query<Entity, With<Window>>,
    mut keyboard: MessageWriter<bevy::input::keyboard::KeyboardInput>,
) {
    let Ok(entity) = windows.single() else {
        return;
    };
    for (code, down) in surface.key_changes() {
        if let Some(key) = keys::key_for(code) {
            keyboard.write(bevy::input::keyboard::KeyboardInput {
                key_code: key,
                logical_key: bevy::input::keyboard::Key::Unidentified(
                    bevy::input::keyboard::NativeKey::Unidentified,
                ),
                state: if down {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                },
                text: None,
                repeat: false,
                window: entity,
            });
        }
    }
}

/// The Android Back button (and the system back swipe) arrives as `BrowserBack`; the game only
/// knows Escape. New Escape events are appended, so nothing already queued is rewritten.
/// Online matches: the host and client controls code lives elsewhere, so the local robot is
/// announced to the overlay from here (single-player announces it from the battle itself).
fn network_demand(
    session: Res<crate::battle::Session>,
    net: Res<crate::multiplayer::Multiplayer>,
    nav: Res<crate::frontend::Navigation>,
) {
    if !session.network || nav.page != crate::frontend::Page::Match {
        return;
    }
    let (id, paused) = net.local_robot(&session);
    if !paused
        && let Some(r) = session.robots.iter().find(|r| r.id as usize == id)
        && let Some(doc) = &r.document
    {
        controls::demand(doc, r.rig.as_ref(), r.bodies.first().copied());
    }
}

/// The on-screen keyboard follows the focused text field of the legacy UI.
#[cfg(target_os = "android")]
fn soft_keyboard(state: Res<crate::legacy_ui::State>, mut shown: Local<bool>) {
    let want = !state.focused.is_empty();
    if want == *shown {
        return;
    }
    *shown = want;
    if let Some(app) = bevy::android::ANDROID_APP.get() {
        if want {
            app.show_soft_input(true);
        } else {
            app.hide_soft_input(true);
        }
    }
}

#[cfg(not(target_os = "android"))]
fn soft_keyboard() {}

#[derive(Component)]
struct StripRoot;
#[derive(Component)]
struct StripText;

/// The keyboard covers most of a landscape phone, so the text being edited is mirrored in a
/// strip along the top edge.
fn text_strip(
    mut commands: Commands,
    state: Res<crate::legacy_ui::State>,
    output: Res<crate::legacy_ui::Output>,
    root: Query<Entity, With<StripRoot>>,
    mut text: Query<&mut Text, With<StripText>>,
    mut blink: Local<(f32, String)>,
    time: Res<Time<Real>>,
) {
    if !cfg!(target_os = "android") {
        return;
    }
    let name = &state.focused;
    let field = output.fields.get(name);
    let have = root.single().is_ok();
    let want = field.is_some();
    if want != have {
        for e in &root {
            commands.entity(e).despawn();
        }
        if want {
            commands
                .spawn((
                    StripRoot,
                    GlobalZIndex(1200),
                    bevy::picking::Pickable::IGNORE,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(8.0),
                        right: Val::Percent(8.0),
                        top: Val::Px(64.0),
                        min_height: Val::Px(46.0),
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(2.0)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.07, 0.08, 0.1, 0.95)),
                    BorderColor::all(Color::srgb(0.55, 0.88, 1.0)),
                ))
                .with_children(|p| {
                    p.spawn((
                        StripText,
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(22.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                    ));
                });
        }
        blink.1.clear();
    }
    let Some(field) = field else { return };
    let value = state.values.get(name).unwrap_or(&field.value);
    let caret = (time.elapsed_secs() * 2.0) as u32 % 2 == 0;
    let line = format!("{value}{}", if caret { "|" } else { " " });
    if blink.1 != line {
        for mut t in &mut text {
            t.0.clone_from(&line);
        }
        blink.1 = line;
    }
}

fn back_is_escape(
    mut keys: ResMut<Messages<bevy::input::keyboard::KeyboardInput>>,
    mut cursor: Local<bevy::ecs::message::MessageCursor<bevy::input::keyboard::KeyboardInput>>,
    mut surface: ResMut<Surface>,
) {
    use bevy::input::keyboard::{Key, KeyboardInput};
    let mut window = None;
    let backs = cursor
        .read(&keys)
        .filter(|k| k.logical_key == Key::BrowserBack)
        .map(|k| {
            window = Some(k.window);
            k.state
        })
        .collect::<Vec<_>>();
    let menu = surface.take_menu_tap();
    let Some(window) = window.or_else(|| menu.then(|| surface.window_entity()).flatten()) else {
        return;
    };
    let mut states = backs;
    if menu {
        states.extend([ButtonState::Pressed, ButtonState::Released]);
    }
    for state in states {
        keys.write(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state,
            text: None,
            repeat: false,
            window,
        });
    }
}

/// Screen angle grows clockwise (y down); a part seen from above should follow the fingers.
/// Flip this sign if a workshop surface rotates the opposite way.
const TWIST_SIGN: f32 = -1.0;

#[allow(clippy::too_many_arguments, reason = "Input adapter")]
fn translate(
    mut touches: MessageReader<TouchInput>,
    mut state: ResMut<TouchState>,
    mut surface: ResMut<Surface>,
    mut windows: Query<(Entity, &mut Window)>,
    mut buttons: MessageWriter<MouseButtonInput>,
    mut wheel: MessageWriter<MouseWheel>,
    mut ui: ResMut<crate::legacy_ui::State>,
    time: Res<Time<Real>>,
) {
    let Ok((entity, mut window)) = windows.single_mut() else {
        return;
    };
    let size = [window.width(), window.height()];
    surface.set_window(size);
    surface.set_window_entity(entity);
    for touch in touches.read() {
        let point = [touch.position.x, touch.position.y];
        match touch.phase {
            TouchPhase::Started => {
                let owner = surface.begin(touch.id, point);
                if owner == Owner::Mouse {
                    state.fingers.insert(touch.id, touch.position);
                }
                state.owners.insert(touch.id, owner);
            }
            TouchPhase::Moved => match state.owners.get(&touch.id) {
                Some(Owner::Mouse) => {
                    state.fingers.insert(touch.id, touch.position);
                }
                Some(Owner::Edit) => surface.drag(touch.id, point),
                Some(Owner::Stick) => surface.stick_move(touch.id, point),
                _ => (),
            },
            TouchPhase::Ended | TouchPhase::Canceled => {
                state.fingers.remove(&touch.id);
                if let Some(owner) = state.owners.remove(&touch.id) {
                    surface.end(touch.id, owner);
                }
            }
        }
        mouse_from_fingers(
            &mut state,
            entity,
            &mut window,
            &mut buttons,
            &mut wheel,
            &mut ui,
            time.elapsed_secs(),
        );
    }
    surface.tick(time.delta_secs());
    two_finger_placing(&mut state, &mut ui);
    let single = state.fingers.len() == 1;
    if ui.touch_pointer != single {
        ui.touch_pointer = single;
    }
}

fn mouse_from_fingers(
    state: &mut TouchState,
    entity: Entity,
    window: &mut Window,
    buttons: &mut MessageWriter<MouseButtonInput>,
    wheel: &mut MessageWriter<MouseWheel>,
    ui: &mut crate::legacy_ui::State,
    now: f32,
) {
    let placing = ui.touch_placing;
    let count = state.fingers.len();
    // Camera orbit/zoom: two fingers normally, three while a part is being placed (two
    // fingers then rotate/raise the part).
    let orbit = if placing { 3 } else { 2 };
    if count >= 2 {
        state.quiet = true;
    }
    let wanted = match (state.quiet, count) {
        (_, 0) => None,
        (false, 1) => Some(MouseButton::Left),
        (_, c) if c >= orbit => Some(MouseButton::Right),
        _ => None,
    };
    if count == 0 {
        if let Some(tap) = finished_tap(state.pointer, state.quiet, now) {
            ui.touch_tap = Some(tap);
        }
        state.pointer = Pointer::Idle;
        state.quiet = false;
    } else if !(placing && count < orbit && (count >= 2 || state.quiet)) {
        // Placing with two fingers (or after them) freezes the cursor, so the part does not move.
        let (&id, &position) = state.fingers.iter().next().unwrap();
        let cursor = if count >= 2 {
            state.fingers.values().sum::<Vec2>() / count as f32
        } else {
            cursor_for_finger(state, ui, id, position, placing, now)
        };
        state.cursor = Some(cursor);
        window.set_cursor_position(Some(cursor));
    }
    if wanted != state.held {
        if let Some(button) = state.held.take() {
            if button == MouseButton::Left && count >= 2 {
                // The first finger release must not count as a click.
                ui.touch_suppress_click = true;
            }
            buttons.write(MouseButtonInput {
                button,
                state: ButtonState::Released,
                window: entity,
            });
        }
        if let Some(button) = wanted {
            buttons.write(MouseButtonInput {
                button,
                state: ButtonState::Pressed,
                window: entity,
            });
            state.held = Some(button);
        }
        state.pinch = None;
    }
    // Pinch zooms the camera, measured between the two fingers farthest apart.
    if count >= orbit {
        let distance = farthest_pair(&state.fingers);
        if let Some(previous) = state.pinch.filter(|p| *p > 1.0) {
            wheel.write(MouseWheel {
                unit: MouseScrollUnit::Line,
                x: 0.0,
                phase: TouchPhase::Moved,
                y: (distance / previous - 1.0) * PINCH_WHEEL_GAIN,
                window: entity,
            });
        }
        state.pinch = Some(distance);
    }
    if count == 0 {
        state.held = None;
    }
}

/// Absolute for ordinary UI; relative (continuing from the part own position) when a single
/// finger starts inside the placement view while a part is being placed.
fn cursor_for_finger(
    state: &mut TouchState,
    ui: &crate::legacy_ui::State,
    id: u64,
    position: Vec2,
    placing: bool,
    now: f32,
) -> Vec2 {
    match state.pointer {
        Pointer::Relative {
            finger,
            last,
            cursor,
            start,
            at,
        } if finger == id => {
            let mut next = cursor + (position - last);
            if let Some([lo, hi]) = ui.touch_region {
                next = next.clamp(lo, hi);
            }
            state.pointer = Pointer::Relative {
                finger,
                last: position,
                cursor: next,
                start,
                at,
            };
            next
        }
        Pointer::Absolute(finger) if finger == id => position,
        _ => {
            let inside = ui
                .touch_region
                .is_some_and(|[lo, hi]| position.cmpge(lo).all() && position.cmple(hi).all());
            if placing && inside {
                let cursor = ui.touch_anchor.or(state.cursor).unwrap_or(position);
                state.pointer = Pointer::Relative {
                    finger: id,
                    last: position,
                    cursor,
                    start: position,
                    at: now,
                };
                cursor
            } else {
                state.pointer = Pointer::Absolute(id);
                position
            }
        }
    }
}

/// Largest distance between any two fingers: a stable zoom measure with three or more.
fn farthest_pair(fingers: &BTreeMap<u64, Vec2>) -> f32 {
    let points: Vec<_> = fingers.values().collect();
    let mut best = 0.0f32;
    for (i, a) in points.iter().enumerate() {
        for b in &points[i + 1..] {
            best = best.max(a.distance(**b));
        }
    }
    best
}

fn wrap(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    if angle > PI {
        angle - TAU
    } else if angle < -PI {
        angle + TAU
    } else {
        angle
    }
}

/// Chooses and applies the two-finger placement mode once per frame.
fn two_finger_placing(state: &mut TouchState, ui: &mut crate::legacy_ui::State) {
    let label = |mode: Two| match mode {
        Two::Rotate => "ROTATE",
        Two::Height => "HEIGHT",
        _ => "",
    };
    if !ui.touch_placing || state.fingers.len() != 2 {
        state.two = TwoFinger::default();
        if !ui.touch_mode.is_empty() {
            ui.touch_mode = "";
        }
        return;
    }
    let mut points = state.fingers.values();
    let (a, b) = (*points.next().unwrap(), *points.next().unwrap());
    let angle = (b.y - a.y).atan2(b.x - a.x);
    let centroid = (a + b) / 2.0;
    let radius = a.distance(b) / 2.0;
    let two = &mut state.two;
    match two.mode {
        Two::None => {
            *two = TwoFinger {
                mode: Two::Undecided,
                angle0: angle,
                centroid0: centroid,
                last_angle: angle,
                last_y: centroid.y,
            };
        }
        Two::Undecided => {
            // Compare fingertip travel from the two motions; the clearer one wins. Sideways
            // drift of the pair is ignored, so a gesture is never both.
            let twist = wrap(angle - two.angle0);
            let arc = twist.abs() * radius;
            let rise = (centroid.y - two.centroid0.y).abs();
            if arc.max(rise) >= MODE_START_PX {
                if arc >= rise {
                    two.mode = Two::Rotate;
                    ui.touch_twist += TWIST_SIGN * twist;
                    two.last_angle = angle;
                } else {
                    two.mode = Two::Height;
                    ui.touch_height += centroid.y - two.centroid0.y;
                    two.last_y = centroid.y;
                }
            }
        }
        Two::Rotate => {
            let delta = wrap(angle - two.last_angle);
            if delta != 0.0 {
                ui.touch_twist += TWIST_SIGN * delta;
            }
            two.last_angle = angle;
        }
        Two::Height => {
            let delta = centroid.y - two.last_y;
            if delta != 0.0 {
                ui.touch_height += delta;
            }
            two.last_y = centroid.y;
        }
    }
    let text = label(two.mode);
    if ui.touch_mode != text {
        ui.touch_mode = text;
    }
}

#[derive(Component)]
struct ModeBadge;

/// Small label in the top centre telling which two-finger placement mode is active.
fn badge(
    mut commands: Commands,
    ui: Res<crate::legacy_ui::State>,
    mut badges: Query<(Entity, &Children), With<ModeBadge>>,
    mut texts: Query<&mut Text>,
    mut visibility: Query<&mut Visibility>,
) {
    let Ok((entity, children)) = badges.single_mut() else {
        commands.spawn((
            ModeBadge,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(12.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            GlobalZIndex(1100),
            Visibility::Hidden,
            children![(
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(22.0),
                    ..default()
                },
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)),
            )],
        ));
        return;
    };
    if let Some(child) = children.first()
        && let Ok(mut text) = texts.get_mut(*child)
        && text.0 != ui.touch_mode
    {
        text.0 = ui.touch_mode.to_string();
    }
    if let Ok(mut v) = visibility.get_mut(entity) {
        let wanted = if ui.touch_mode.is_empty() {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *v != wanted {
            *v = wanted;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fingers(state: &mut TouchState, a: Vec2, b: Vec2) {
        state.fingers.insert(1, a);
        state.fingers.insert(2, b);
    }
    fn placing() -> (TouchState, crate::legacy_ui::State) {
        let mut ui = crate::legacy_ui::State::default();
        ui.touch_placing = true;
        (TouchState::default(), ui)
    }

    #[test]
    fn twist_in_place_selects_rotation_and_never_changes_height() {
        let (mut state, mut ui) = placing();
        fingers(&mut state, Vec2::new(100., 100.), Vec2::new(200., 100.));
        two_finger_placing(&mut state, &mut ui);
        // Rotate the pair by about 20 degrees around its centre.
        let (s, c) = 20f32.to_radians().sin_cos();
        fingers(
            &mut state,
            Vec2::new(150. - 50. * c, 100. - 50. * s),
            Vec2::new(150. + 50. * c, 100. + 50. * s),
        );
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "ROTATE");
        assert!((ui.touch_twist.abs() - 20f32.to_radians()).abs() < 1e-3);
        // Moving up/down afterwards must not switch to height.
        fingers(&mut state, Vec2::new(100., 300.), Vec2::new(200., 300.));
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "ROTATE");
        assert_eq!(ui.touch_height, 0.0);
    }

    #[test]
    fn vertical_drag_selects_height_and_freezes_rotation() {
        let (mut state, mut ui) = placing();
        fingers(&mut state, Vec2::new(100., 100.), Vec2::new(200., 100.));
        two_finger_placing(&mut state, &mut ui);
        fingers(&mut state, Vec2::new(105., 150.), Vec2::new(205., 150.));
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "HEIGHT");
        assert_eq!(ui.touch_height, 50.0);
        fingers(&mut state, Vec2::new(100., 150.), Vec2::new(190., 200.));
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_twist, 0.0);
    }

    #[test]
    fn small_jitter_starts_no_mode() {
        let (mut state, mut ui) = placing();
        fingers(&mut state, Vec2::new(100., 100.), Vec2::new(200., 100.));
        two_finger_placing(&mut state, &mut ui);
        fingers(&mut state, Vec2::new(102., 103.), Vec2::new(201., 98.));
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "");
    }

    #[test]
    fn lifting_a_finger_resets_the_gesture() {
        let (mut state, mut ui) = placing();
        fingers(&mut state, Vec2::new(100., 100.), Vec2::new(200., 100.));
        two_finger_placing(&mut state, &mut ui);
        fingers(&mut state, Vec2::new(100., 200.), Vec2::new(200., 200.));
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "HEIGHT");
        state.fingers.remove(&2);
        two_finger_placing(&mut state, &mut ui);
        assert_eq!(ui.touch_mode, "");
        assert_eq!(state.two.mode, Two::None);
    }

    #[test]
    fn single_finger_in_the_placement_view_moves_the_part_relatively() {
        let (mut state, mut ui) = placing();
        ui.touch_region = Some([Vec2::new(0., 0.), Vec2::new(500., 500.)]);
        ui.touch_anchor = Some(Vec2::new(300., 300.));
        state.fingers.insert(1, Vec2::new(50., 50.));
        // The cursor starts at the part, not under the finger.
        assert_eq!(
            cursor_for_finger(&mut state, &ui, 1, Vec2::new(50., 50.), true, 0.0),
            Vec2::new(300., 300.)
        );
        // Dragging moves it by the finger displacement.
        assert_eq!(
            cursor_for_finger(&mut state, &ui, 1, Vec2::new(60., 45.), true, 0.1),
            Vec2::new(310., 295.)
        );
        // A new touch continues from the part current place.
        state.pointer = Pointer::Idle;
        ui.touch_anchor = Some(Vec2::new(310., 295.));
        assert_eq!(
            cursor_for_finger(&mut state, &ui, 2, Vec2::new(400., 400.), true, 1.0),
            Vec2::new(310., 295.)
        );
    }

    #[test]
    fn a_short_still_touch_is_a_tap_and_a_drag_or_second_finger_is_not() {
        let rel = |last: Vec2, at: f32| Pointer::Relative {
            finger: 1,
            last,
            cursor: Vec2::ZERO,
            start: Vec2::new(100., 100.),
            at,
        };
        let tap = finished_tap(rel(Vec2::new(103., 102.), 1.0), false, 1.2);
        assert_eq!(tap, Some(Vec2::new(103., 102.)));
        assert_eq!(
            finished_tap(rel(Vec2::new(180., 100.), 1.0), false, 1.2),
            None
        );
        assert_eq!(
            finished_tap(rel(Vec2::new(100., 100.), 1.0), false, 2.0),
            None
        );
        assert_eq!(
            finished_tap(rel(Vec2::new(100., 100.), 1.0), true, 1.1),
            None
        );
        assert_eq!(finished_tap(Pointer::Idle, false, 0.0), None);
    }

    #[test]
    fn zoom_uses_the_two_farthest_of_three_fingers() {
        let mut fingers = BTreeMap::new();
        fingers.insert(1, Vec2::new(0., 0.));
        fingers.insert(2, Vec2::new(100., 0.));
        fingers.insert(3, Vec2::new(40., 30.));
        assert_eq!(farthest_pair(&fingers), 100.0);
        fingers.insert(3, Vec2::new(0., 300.));
        assert!((farthest_pair(&fingers) - 316.2278).abs() < 0.01);
    }

    #[test]
    fn touches_outside_the_placement_view_stay_absolute() {
        let (mut state, mut ui) = placing();
        ui.touch_region = Some([Vec2::new(0., 0.), Vec2::new(500., 500.)]);
        ui.touch_anchor = Some(Vec2::new(300., 300.));
        assert_eq!(
            cursor_for_finger(&mut state, &ui, 1, Vec2::new(900., 100.), true, 0.0),
            Vec2::new(900., 100.)
        );
    }
}
