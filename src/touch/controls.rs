//! On-screen robot controls: one translucent widget per bound key.
//!
//! The surface only exists while a robot is being driven (the simulation calls [`demand`]).
//! Widgets press the same native keys the robot is bound to, so the simulation, the network
//! and the AI see exactly what a keyboard would produce. Layouts are stored per robot in the
//! client-local settings directory, never inside the game data.
use arena_core::robot::RobotDefinition;
use arena_input::{Editor, HoldZone, Layout, Px, Role, Spec, Tracker, resolve, store};
use bevy::prelude::*;
use std::{collections::BTreeSet, path::PathBuf, sync::Mutex};

/// Who owns a finger that went down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Falls through to the emulated mouse.
    Mouse,
    Widget,
    Edit,
    Zone,
    /// The always-available menu button.
    Menu,
    /// The floating drive stick.
    Stick,
}

struct Demand {
    hash: u64,
    name: String,
    specs: Vec<Spec>,
    seen: bool,
    drive: Option<super::drive::DriveMap>,
    body: Option<Entity>,
}

static DEMAND: Mutex<Demand> = Mutex::new(Demand {
    hash: 0,
    name: String::new(),
    specs: Vec::new(),
    seen: false,
    drive: None,
    body: None,
});

/// Called every frame by code that feeds the robot's controls from keys. No-op off Android.
#[cfg(target_os = "android")]
pub fn demand(
    robot: &RobotDefinition,
    rig: Option<&arena_core::mechanism::Rig>,
    body: Option<Entity>,
) {
    let hash = signature(robot) ^ u64::from(rig.is_some());
    let Ok(mut d) = DEMAND.lock() else {
        return;
    };
    if d.hash != hash || d.name != robot.name {
        d.hash = hash;
        d.name = robot.name.clone();
        d.drive = rig.and_then(|rig| super::drive::DriveMap::new(robot, rig));
        // The stick replaces the buttons that only exist to steer.
        let hidden = d.drive.as_ref().map(|m| m.codes()).unwrap_or_default();
        d.specs = specs(robot)
            .into_iter()
            .filter(|s| !hidden.contains(&s.code))
            .collect();
    }
    d.body = body;
    d.seen = true;
}

/// Analog key levels (native code -> 0..1) from touch widgets, read where keyboard keys are
/// sampled: a key is simply the discrete special case of an analog input.
#[cfg(target_os = "android")]
static ANALOG: Mutex<Vec<(i32, f32)>> = Mutex::new(Vec::new());

#[cfg(target_os = "android")]
pub fn set_analog(levels: &[(i32, f32)]) {
    if let Ok(mut a) = ANALOG.lock()
        && a.as_slice() != levels
    {
        a.clear();
        a.extend_from_slice(levels);
    }
}

/// Analog level of a native key code; always 0 where there is no touch layer.
#[cfg(target_os = "android")]
pub fn analog(code: i32) -> f32 {
    ANALOG
        .lock()
        .map(|a| {
            a.iter()
                .filter(|(c, _)| *c == code)
                .map(|(_, l)| *l)
                .fold(0.0, f32::max)
        })
        .unwrap_or(0.0)
}

#[cfg(not(target_os = "android"))]
#[inline(always)]
pub fn set_analog(_: &[(i32, f32)]) {}

#[cfg(not(target_os = "android"))]
#[inline(always)]
pub fn analog(_: i32) -> f32 {
    0.0
}

#[cfg(not(target_os = "android"))]
#[inline(always)]
pub fn demand(_: &RobotDefinition, _: Option<&arena_core::mechanism::Rig>, _: Option<Entity>) {}

fn signature(robot: &RobotDefinition) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
    };
    for c in &robot.controllers {
        eat(c.name.as_bytes());
        eat(&c.kind.to_le_bytes());
        for p in c.position {
            eat(&p.to_le_bytes());
        }
        for key in &c.keys {
            for k in key {
                eat(&k.to_le_bytes());
            }
        }
    }
    h
}

/// One widget per keyboard-bound key, ordered by position in the wiring grid.
pub fn specs(robot: &RobotDefinition) -> Vec<Spec> {
    let mut order: Vec<_> = robot.controllers.iter().enumerate().collect();
    order.sort_by_key(|(_, c)| (c.position[1], c.position[0]));
    let mut out = Vec::new();
    for (group, c) in order {
        let name = c.name.strip_prefix("Name: ").unwrap_or(&c.name).to_string();
        for (index, native) in c.keys.iter().enumerate() {
            if native.first() != Some(&0) {
                continue; // Non-keyboard devices are not supported by the simulation either.
            }
            let code = native
                .get(native.len().saturating_sub(2))
                .copied()
                .unwrap_or(-1);
            let Some(key) = super::keys::key_for(code) else {
                continue;
            };
            let role = match (c.kind, index) {
                (1, 0) => Role::Plus,
                (1, _) => Role::Minus,
                (2, _) => Role::Switch,
                _ => Role::Button,
            };
            out.push(Spec {
                id: format!("{}-{}:{index}", c.position[0], c.position[1]),
                group: group as u32,
                role,
                name: name.clone(),
                key: super::keys::caption(key),
                code,
            });
        }
    }
    out
}

#[derive(Resource, Default)]
pub struct Surface {
    visible: bool,
    edit: bool,
    robot: String,
    hash: u64,
    specs: Vec<Spec>,
    layout: Layout,
    tracker: Tracker,
    editor: Editor,
    hold: HoldZone,
    zone_finger: Option<u64>,
    dir: Option<PathBuf>,
    window: [f32; 2],
    unseen: f32,
    revision: u64,
    pressed_codes: BTreeSet<i32>,
    widget_fingers: Vec<(u64, String)>,
    pub stick: super::drive::StickState,
    menu_finger: Option<u64>,
    menu_tap: bool,
    window_entity: Option<Entity>,
}

const ZONE: f32 = 84.0;
const MENU: f32 = 48.0;

impl Surface {
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn editing(&self) -> bool {
        self.edit
    }
    pub fn window(&self) -> [f32; 2] {
        self.window
    }

    pub fn set_window_entity(&mut self, e: Entity) {
        self.window_entity = Some(e);
    }
    pub fn window_entity(&self) -> Option<Entity> {
        self.window_entity
    }
    /// True once per tap on the menu button.
    pub fn take_menu_tap(&mut self) -> bool {
        std::mem::take(&mut self.menu_tap)
    }

    /// Small always-visible button that opens the pause menu (same as Escape / Back).
    fn menu(&self) -> Px {
        Px {
            cx: self.window[0] - ZONE - 8.0 - 8.0 - MENU / 2.0,
            cy: ZONE / 2.0 + 8.0,
            w: MENU,
            h: MENU,
        }
    }

    pub fn set_window(&mut self, size: [f32; 2]) {
        if self.window != size {
            self.window = size;
            self.revision += 1;
        }
    }

    fn zone(&self) -> Px {
        Px {
            cx: self.window[0] - ZONE / 2.0 - 8.0,
            cy: ZONE / 2.0 + 8.0,
            w: ZONE,
            h: ZONE,
        }
    }

    fn rects(&self) -> Vec<(usize, Px)> {
        self.layout
            .items
            .iter()
            .enumerate()
            .map(|(i, p)| (i, Px::from_rect(p.rect, self.window)))
            .collect()
    }

    pub fn begin(&mut self, finger: u64, p: [f32; 2]) -> Owner {
        if !self.visible {
            return Owner::Mouse;
        }
        if self.zone().contains(p) && self.zone_finger.is_none() {
            self.zone_finger = Some(finger);
            return Owner::Zone;
        }
        if !self.edit && self.menu().contains(p) && self.menu_finger.is_none() {
            self.menu_finger = Some(finger);
            self.revision += 1;
            return Owner::Menu;
        }
        if self.edit {
            let window = self.window;
            self.editor.begin(finger, p, &self.layout, window);
            return Owner::Edit;
        }
        let rects = self.rects();
        let list: Vec<Px> = rects.iter().map(|(_, r)| *r).collect();
        if let Some(i) = resolve(p, &list) {
            let id = self.layout.items[i].id.clone();
            self.tracker.down(finger, id.clone());
            self.widget_fingers.push((finger, id));
            return Owner::Widget;
        }
        // Anywhere else in the right part of the screen starts the drive stick.
        if self.stick.map.is_some() && self.stick.active.is_none() && p[0] > self.window[0] * 0.45 {
            let radius = super::drive::StickState::radius(self.window);
            self.stick.active = Some((finger, arena_input::Stick::new(p, radius)));
            return Owner::Stick;
        }
        Owner::Mouse
    }

    pub fn stick_move(&mut self, finger: u64, p: [f32; 2]) {
        if let Some((f, stick)) = &mut self.stick.active
            && *f == finger
        {
            stick.move_to(p);
        }
    }

    pub fn drag(&mut self, finger: u64, p: [f32; 2]) {
        let window = self.window;
        self.editor.drag(finger, p, &mut self.layout, window);
        self.revision += 1;
    }

    pub fn end(&mut self, finger: u64, owner: Owner) {
        match owner {
            Owner::Widget => {
                self.tracker.up(finger);
                self.widget_fingers.retain(|(f, _)| *f != finger);
            }
            Owner::Edit => {
                if self.editor.end(finger) {
                    self.save();
                }
            }
            Owner::Zone => {
                if self.zone_finger == Some(finger) {
                    self.zone_finger = None;
                    // A plain tap on DONE leaves arranging at once; entering needs the hold.
                    if self.edit && self.hold.progress() < 1.0 {
                        self.edit = false;
                        self.tracker.clear();
                        self.widget_fingers.clear();
                        self.save();
                        self.revision += 1;
                    }
                }
            }
            Owner::Menu => {
                if self.menu_finger == Some(finger) {
                    self.menu_finger = None;
                    self.menu_tap = true;
                    self.revision += 1;
                }
            }
            Owner::Stick => {
                if self
                    .stick
                    .active
                    .as_ref()
                    .is_some_and(|(f, _)| *f == finger)
                {
                    self.stick.active = None;
                }
            }
            Owner::Mouse => (),
        }
    }

    /// Advances the edit-mode hold zone.
    pub fn tick(&mut self, dt: f32) {
        if !self.visible {
            return;
        }
        let before = (self.hold.progress() * 20.0) as i32;
        if self.hold.update(self.zone_finger.is_some(), dt) {
            self.edit = !self.edit;
            self.tracker.clear();
            self.widget_fingers.clear();
            if !self.edit {
                self.save();
            }
            self.revision += 1;
        } else if before != (self.hold.progress() * 20.0) as i32 {
            self.revision += 1;
        }
    }

    /// Key presses/releases implied by the held widgets since the last call.
    pub fn key_changes(&mut self) -> Vec<(i32, bool)> {
        let wanted: BTreeSet<i32> = self
            .specs
            .iter()
            .filter(|s| self.tracker.pressed(&s.id))
            .map(|s| s.code)
            .collect();
        let mut changes: Vec<(i32, bool)> = self
            .pressed_codes
            .difference(&wanted)
            .map(|c| (*c, false))
            .collect();
        changes.extend(wanted.difference(&self.pressed_codes).map(|c| (*c, true)));
        self.pressed_codes = wanted;
        changes
    }

    fn save(&self) {
        if let Some(dir) = &self.dir
            && let Err(e) = store::save(dir, &self.robot, &self.layout)
        {
            warn!("Cannot save the touch layout: {e}");
        }
    }
}

/// Client-local storage next to the settings file, apart from the game data.
pub fn configure(mut surface: ResMut<Surface>, options: Res<crate::Options>) {
    surface.dir = options
        .settings_file
        .parent()
        .map(|p| p.join("touch-layouts"));
}

/// Shows or hides the surface from the simulation's demand and (re)loads layouts.
pub fn sync(mut surface: ResMut<Surface>, time: Res<Time<Real>>) {
    let seen = DEMAND
        .lock()
        .map(|mut d| std::mem::replace(&mut d.seen, false))
        .unwrap_or(false);
    if seen {
        surface.unseen = 0.0;
        let (hash, name, specs, drive, body) = {
            let d = DEMAND.lock().unwrap();
            (
                d.hash,
                d.name.clone(),
                d.specs.clone(),
                d.drive.clone(),
                d.body,
            )
        };
        surface.stick.body = body;
        if !surface.visible || surface.hash != hash || surface.robot != name {
            let aspect = (surface.window[0] / surface.window[1].max(1.0)).max(1.0);
            let mut layout = surface
                .dir
                .as_deref()
                .and_then(|dir| store::load(dir, &name))
                .unwrap_or_default();
            layout.reconcile(&specs, aspect);
            surface.layout = layout;
            surface.hash = hash;
            surface.robot = name;
            surface.specs = specs;
            surface.stick.map = drive;
            surface.stick.release();
            surface.visible = true;
            surface.revision += 1;
        }
    } else if surface.visible {
        surface.unseen += time.delta_secs();
        if surface.unseen > 0.3 {
            // The robot is no longer driven: release everything and hide.
            surface.tracker.clear();
            surface.widget_fingers.clear();
            surface.zone_finger = None;
            surface.stick.release();
            surface.stick.map = None;
            if surface.edit {
                surface.save();
            }
            surface.edit = false;
            surface.visible = false;
            surface.revision += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing. The widget tree is built once per structural change (which controls exist, edit
// mode on/off). Moving, resizing, the hold ring and press highlights only update components
// in place, so dragging never spawns entities or creates new glyph atlases per frame.
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
pub struct Overlay;

#[derive(Component)]
pub struct WidgetUi {
    id: String,
    rest: Color,
    held: Color,
    line: Color,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Button,
    SwitchPill,
    SwitchDot,
    Sign,
    Name,
    Key,
    Handle,
}

#[derive(Component)]
pub struct PartOf {
    id: String,
    part: Part,
}

#[derive(Component)]
pub struct ZoneUi;

#[derive(Component)]
pub struct ZoneText;

#[derive(Component)]
pub struct MenuUi;

fn tint(group: u32, saturation: f32, lightness: f32, alpha: f32) -> Color {
    Color::hsla(
        (group as f32 * 47.0 + 200.0) % 360.0,
        saturation,
        lightness,
        alpha,
    )
}

/// Text sizes snap to a few pixel steps: every distinct size owns a glyph atlas.
fn snap(size: f32, floor: f32) -> f32 {
    ((size / 3.0).round() * 3.0).max(floor)
}

fn font_for(part: Part, min: f32) -> f32 {
    match part {
        Part::Sign => snap(min * 0.3, 9.0),
        Part::Name => snap(min * 0.15, 9.0),
        Part::Key => snap(min * 0.13, 9.0),
        _ => 0.0,
    }
}

fn box_for(part: Part, min: f32) -> (f32, f32, f32) {
    // (width, height, corner radius)
    match part {
        Part::Button => (min * 0.22, min * 0.22, min * 0.11),
        Part::SwitchPill => (min * 0.36, min * 0.18, min * 0.09),
        Part::SwitchDot => (min * 0.11, min * 0.11, min * 0.055),
        Part::Handle => (arena_input::edit::HANDLE, arena_input::edit::HANDLE, 6.0),
        _ => (0.0, 0.0, 0.0),
    }
}

fn base_alpha(role: Role) -> f32 {
    match role {
        Role::Plus => 0.24,
        Role::Minus => 0.12,
        _ => 0.18,
    }
}

/// Hash of everything that changes the entity tree (not positions or sizes).
fn structure(surface: &Surface) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
        }
    };
    eat(&[surface.visible as u8, surface.edit as u8]);
    for s in &surface.specs {
        eat(s.id.as_bytes());
        eat(s.name.as_bytes());
        eat(s.key.as_bytes());
        eat(&[s.role as u8]);
        eat(&s.group.to_le_bytes());
    }
    h
}

pub fn draw(
    mut commands: Commands,
    surface: Res<Surface>,
    overlay: Query<Entity, With<Overlay>>,
    mut widgets: Query<(&WidgetUi, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
    mut parts: Query<(&PartOf, &mut Node), Without<WidgetUi>>,
    mut fonts: Query<(&PartOf, &mut TextFont), Without<WidgetUi>>,
    mut zone: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor),
        (With<ZoneUi>, Without<WidgetUi>, Without<PartOf>),
    >,
    mut zone_text: Query<&mut Text, With<ZoneText>>,
    mut menu: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor),
        (
            With<MenuUi>,
            Without<ZoneUi>,
            Without<WidgetUi>,
            Without<PartOf>,
        ),
    >,
    mut built: Local<u64>,
    mut applied: Local<u64>,
    mut pressed_state: Local<Vec<String>>,
) {
    let shape = structure(&surface);
    if *built != shape {
        *built = shape;
        *applied = u64::MAX;
        for e in &overlay {
            commands.entity(e).despawn();
        }
        if surface.visible {
            spawn_overlay(&mut commands, &surface);
        }
        return;
    }
    if !surface.visible {
        return;
    }
    // Press highlight: touch only the widgets whose state changed.
    let now: Vec<String> = surface.tracker.widgets().cloned().collect();
    let pressed_changed = *pressed_state != now;
    if *applied != surface.revision || pressed_changed {
        *applied = surface.revision;
        for (w, mut node, mut bg, mut border) in &mut widgets {
            let Some(rect) = surface.layout.rect(&w.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            set_node(&mut node, &r);
            let pressed = now.contains(&w.id);
            let want_bg = if pressed { w.held } else { w.rest };
            if bg.0 != want_bg {
                bg.0 = want_bg;
            }
            let want_border = BorderColor::all(border_color(&w.line, pressed, surface.edit));
            if *border != want_border {
                *border = want_border;
            }
        }
        for (p, mut node) in &mut parts {
            let Some(rect) = surface.layout.rect(&p.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            let min = r.w.min(r.h);
            let (w, h, radius) = box_for(p.part, min);
            if w > 0.0 {
                set_size(&mut node, w, h, radius);
            }
        }
        for (p, mut font) in &mut fonts {
            let Some(rect) = surface.layout.rect(&p.id) else {
                continue;
            };
            let r = Px::from_rect(rect, surface.window);
            let size = font_for(p.part, r.w.min(r.h));
            if size > 0.0 && font.font_size != FontSize::Px(size) {
                font.font_size = FontSize::Px(size);
            }
        }
        let z = surface.zone();
        let progress = surface.hold.progress();
        for (mut node, mut bg, mut border) in &mut zone {
            set_node(&mut node, &z);
            let want = Color::srgba(1.0, 1.0, 1.0, 0.04 + 0.4 * progress);
            if bg.0 != want {
                bg.0 = want;
            }
            *border = BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.2 + 0.5 * progress));
        }
        let held = surface.menu_finger.is_some();
        let m = surface.menu();
        for (mut node, mut bg, mut border) in &mut menu {
            set_node(&mut node, &m);
            bg.0 = Color::srgba(0.1, 0.11, 0.13, if held { 0.85 } else { 0.5 });
            *border = BorderColor::all(Color::srgba(
                0.85,
                0.88,
                0.92,
                if held { 1.0 } else { 0.55 },
            ));
        }
        for mut text in &mut zone_text {
            let want = if surface.edit { "DONE" } else { "HOLD" };
            if text.0 != want {
                text.0 = want.into();
            }
        }
        *pressed_state = now;
    }
}

fn border_color(base: &Color, pressed: bool, edit: bool) -> Color {
    // Idle: a faint outline that stays out of the picture. Edit: clearly framed blocks.
    let alpha = if pressed {
        1.0
    } else if edit {
        0.95
    } else {
        0.34
    };
    base.with_alpha(alpha)
}

fn set_size(node: &mut Node, w: f32, h: f32, radius: f32) {
    let (w, h, r) = (Val::Px(w), Val::Px(h), BorderRadius::all(Val::Px(radius)));
    if node.width != w {
        node.width = w;
    }
    if node.height != h {
        node.height = h;
    }
    if node.border_radius != r {
        node.border_radius = r;
    }
}

fn set_node(node: &mut Node, r: &Px) {
    let min = r.w.min(r.h);
    let (left, top) = (Val::Px(r.cx - r.w / 2.0), Val::Px(r.cy - r.h / 2.0));
    if node.left != left {
        node.left = left;
    }
    if node.top != top {
        node.top = top;
    }
    set_size(node, r.w, r.h, min / 2.0);
    let border = UiRect::all(Val::Px((min * 0.03).max(1.5)));
    if node.border != border {
        node.border = border;
    }
}

fn spawn_overlay(commands: &mut Commands, surface: &Surface) {
    let root = commands
        .spawn((
            Overlay,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            // Arranging dims the game so the blocks stand out.
            BackgroundColor(Color::srgba(
                0.0,
                0.0,
                0.0,
                if surface.edit { 0.5 } else { 0.0 },
            )),
            GlobalZIndex(1000),
        ))
        .id();
    for spec in &surface.specs {
        let Some(rect) = surface.layout.rect(&spec.id) else {
            continue;
        };
        let r = Px::from_rect(rect, surface.window);
        let widget = spawn_widget(commands, spec, r, surface.edit);
        commands.entity(root).add_child(widget);
    }
    let zone = surface.zone();
    let zone_node = commands
        .spawn((
            ZoneUi,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(zone.cx - zone.w / 2.0),
                top: Val::Px(zone.cy - zone.h / 2.0),
                width: Val::Px(zone.w),
                height: Val::Px(zone.h),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(zone.w / 2.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.04)),
            BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.2)),
        ))
        .with_children(|p| {
            p.spawn((
                ZoneText,
                Text::new(if surface.edit { "DONE" } else { "HOLD" }),
                TextFont {
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.5)),
            ));
        })
        .id();
    commands.entity(root).add_child(zone_node);
    if !surface.edit {
        let m = surface.menu();
        let bar = |p: &mut ChildSpawnerCommands| {
            p.spawn((
                Node {
                    width: Val::Px(m.w * 0.42),
                    height: Val::Px(3.0),
                    border_radius: BorderRadius::all(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.92, 0.94, 0.97, 0.85)),
            ));
        };
        let menu_node = commands
            .spawn((
                MenuUi,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(m.cx - m.w / 2.0),
                    top: Val::Px(m.cy - m.h / 2.0),
                    width: Val::Px(m.w),
                    height: Val::Px(m.h),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(m.w / 2.0)),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.1, 0.11, 0.13, 0.5)),
                BorderColor::all(Color::srgba(0.85, 0.88, 0.92, 0.55)),
            ))
            .with_children(|p| {
                bar(p);
                bar(p);
                bar(p);
            })
            .id();
        commands.entity(root).add_child(menu_node);
    }
}

fn spawn_widget(commands: &mut Commands, spec: &Spec, r: Px, edit: bool) -> Entity {
    let min = r.w.min(r.h);
    let id = &spec.id;
    let line = tint(spec.group, 0.6, 0.74, 1.0);
    let (rest, held) = if edit {
        (
            tint(spec.group, 0.55, 0.55, base_alpha(spec.role) + 0.14),
            tint(spec.group, 0.6, 0.7, 0.6),
        )
    } else {
        (line.with_alpha(0.05), line.with_alpha(0.4))
    };
    let (soft, faint) = if edit {
        (
            tint(spec.group, 0.45, 0.9, 0.95),
            tint(spec.group, 0.35, 0.9, 0.7),
        )
    } else {
        (line.with_alpha(0.5), line.with_alpha(0.0))
    };
    let name: String = spec.name.chars().take(9).collect();
    let part = |p: Part| PartOf {
        id: id.clone(),
        part: p,
    };
    let text_font = |p: Part| TextFont {
        font_size: FontSize::Px(font_for(p, min)),
        ..default()
    };
    commands
        .spawn((
            WidgetUi {
                id: id.clone(),
                rest,
                held,
                line,
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(r.cx - r.w / 2.0),
                top: Val::Px(r.cy - r.h / 2.0),
                width: Val::Px(r.w),
                height: Val::Px(r.h),
                border: UiRect::all(Val::Px((min * 0.03).max(1.5))),
                border_radius: BorderRadius::all(Val::Px(min / 2.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(2.0),
                ..default()
            },
            BackgroundColor(rest),
            BorderColor::all(border_color(&line, false, edit)),
        ))
        .with_children(|p| {
            // Header icon: its shape tells the control type.
            match spec.role {
                Role::Plus | Role::Minus => {
                    p.spawn((
                        part(Part::Sign),
                        Text::new(if spec.role == Role::Plus { "+" } else { "-" }),
                        text_font(Part::Sign),
                        TextColor(soft),
                    ));
                }
                Role::Switch => {
                    let (w, h, rad) = box_for(Part::SwitchPill, min);
                    let (dw, dh, drad) = box_for(Part::SwitchDot, min);
                    p.spawn((
                        part(Part::SwitchPill),
                        Node {
                            width: Val::Px(w),
                            height: Val::Px(h),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(rad)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::FlexEnd,
                            padding: UiRect::all(Val::Px(2.0)),
                            ..default()
                        },
                        BorderColor::all(soft),
                    ))
                    .with_children(|s| {
                        s.spawn((
                            part(Part::SwitchDot),
                            Node {
                                width: Val::Px(dw),
                                height: Val::Px(dh),
                                border_radius: BorderRadius::all(Val::Px(drad)),
                                ..default()
                            },
                            BackgroundColor(soft),
                        ));
                    });
                }
                Role::Button => {
                    let (w, h, rad) = box_for(Part::Button, min);
                    p.spawn((
                        part(Part::Button),
                        Node {
                            width: Val::Px(w),
                            height: Val::Px(h),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(rad)),
                            ..default()
                        },
                        BorderColor::all(soft),
                    ));
                }
            }
            // Labels only while arranging; during play the shape and the faint outline suffice.
            if edit {
                p.spawn((
                    part(Part::Name),
                    Text::new(name),
                    text_font(Part::Name),
                    TextColor(soft),
                ));
                p.spawn((
                    part(Part::Key),
                    Text::new(spec.key.clone()),
                    text_font(Part::Key),
                    TextColor(faint),
                ));
            }
            if edit {
                let (w, h, rad) = box_for(Part::Handle, min);
                p.spawn((
                    part(Part::Handle),
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(-w / 2.0),
                        bottom: Val::Px(-h / 2.0),
                        width: Val::Px(w),
                        height: Val::Px(h),
                        border_radius: BorderRadius::all(Val::Px(rad)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.6)),
                ));
            }
        })
        .id()
}
