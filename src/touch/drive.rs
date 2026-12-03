//! The floating drive stick.
//!
//! The wiring decides which keys move the robot, so the stick never hard-codes a scheme: the
//! robot's own [`WiringAnalysis`] (the one bots drive with) turns "forward" and "turn" requests
//! into the keys of this particular chassis. The stick presses those keys through the same
//! synthetic keyboard as every other overlay widget, so the simulation, the network and the
//! replay see exactly what a keyboard would produce.
use crate::battle::ai_controls::{AiControls, Intent, WiringAnalysis};
use arena_core::{mechanism::Rig, robot::RobotDefinition};
use arena_input::{Basis, Steer, Stick, drive};
use bevy::prelude::*;
use std::collections::BTreeSet;

/// Everything derived from one robot's wiring; rebuilt only when the wiring changes.
#[derive(Clone)]
pub struct DriveMap {
    ai: AiControls,
    /// `(controller, key, native code)` of every key the analysis uses to move the chassis.
    slots: Vec<(usize, usize, i32)>,
    steering: bool,
}

impl DriveMap {
    /// `None` when no key moves the robot (no wheels or no keyboard binding).
    pub fn new(robot: &RobotDefinition, rig: &Rig) -> Option<Self> {
        let analysis = WiringAnalysis::new(robot, rig);
        let steering = analysis.has_steering();
        let mut probe = AiControls::new(analysis.clone());
        let mut used: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (forward, turn) in [
            (1.0, 0.0),
            (-1.0, 0.0),
            (0.0, 1.0),
            (0.0, -1.0),
            (1.0, 1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (-1.0, -1.0),
        ] {
            let samples = probe.samples_with_spin(
                Intent {
                    forward,
                    turn,
                    fire: false,
                },
                false,
            );
            for (c, keys) in samples.iter().enumerate() {
                for (k, level) in keys.iter().enumerate() {
                    if *level > 0.5 {
                        used.insert((c, k));
                    }
                }
            }
        }
        let slots: Vec<_> = used
            .into_iter()
            .filter_map(|(c, k)| {
                let native = robot.controllers.get(c)?.keys.get(k)?;
                (native.first() == Some(&0))
                    .then(|| native.get(native.len().saturating_sub(2)).copied())
                    .flatten()
                    .map(|code| (c, k, code))
            })
            .collect();
        (!slots.is_empty()).then(|| Self {
            ai: AiControls::new(analysis),
            slots,
            steering,
        })
    }

    /// Native key codes the stick drives; their on-screen buttons are redundant.
    pub fn codes(&self) -> BTreeSet<i32> {
        self.slots.iter().map(|s| s.2).collect()
    }
}

/// Runtime state of the stick (lives inside the touch surface).
#[derive(Default)]
pub struct StickState {
    pub map: Option<DriveMap>,
    pub body: Option<Entity>,
    pub active: Option<(u64, Stick)>,
    steer: Steer,
    /// Screen-space direction of the robot's nose (unit), for the heading marker.
    pub heading: Option<[f32; 2]>,
    /// Analog level per native key code, published to the keyboard sampling.
    pub levels: Vec<(i32, f32)>,
}

impl StickState {
    pub fn radius(window: [f32; 2]) -> f32 {
        (window[1] * 0.19).clamp(48.0, 120.0)
    }

    pub fn release(&mut self) {
        self.active = None;
        self.steer = Steer::default();
        self.levels.clear();
        super::controls::set_analog(&[]);
        self.heading = None;
    }
}

fn flat(v: Vec3) -> [f32; 2] {
    [v.x, v.z]
}

fn unit(v: [f32; 2]) -> Option<[f32; 2]> {
    let l = v[0].hypot(v[1]);
    (l > 1e-4).then(|| [v[0] / l, v[1] / l])
}

/// Converts the stick deflection into pressed keys once per frame.
pub fn update(
    mut surface: ResMut<super::controls::Surface>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    poses: Query<&GlobalTransform>,
) {
    let stick = &mut surface.stick;
    let (Some(map), Some(body)) = (stick.map.as_mut(), stick.body) else {
        stick.release();
        return;
    };
    let Ok(pose) = poses.get(body) else {
        stick.release();
        return;
    };
    let Some((_, camera)) = cameras.iter().find(|(c, _)| c.is_active) else {
        return;
    };
    let nose = unit(flat(pose.rotation() * Vec3::NEG_Z));
    // Screen right/up on the ground. Looking straight down, "up" is the camera's up vector.
    let right = unit(flat(camera.right().as_vec3()));
    let up = unit(flat(camera.up().as_vec3())).or_else(|| unit(flat(camera.forward().as_vec3())));
    let (Some(nose), Some(right), Some(up)) = (nose, right, up) else {
        return;
    };
    let basis = Basis { right, up };
    stick.heading = Some(basis.screen(nose));

    let request = match &stick.active {
        Some((_, s)) => drive(
            nose,
            basis.ground(s.deflection()),
            map.steering,
            &mut stick.steer,
        ),
        None => {
            stick.steer = Steer::default();
            arena_input::Drive::default()
        }
    };
    // Quantised to 1/8 steps so the solver's cache hits on most frames.
    let q = |v: f32| (v * 8.0).round() / 8.0;
    let samples = map.ai.samples_with_spin(
        Intent {
            forward: q(request.forward),
            turn: q(request.turn),
            fire: false,
        },
        false,
    );
    stick.levels.clear();
    for &(c, k, code) in &map.slots {
        let level = samples
            .get(c)
            .and_then(|s| s.get(k))
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        if level > 0.02 {
            stick.levels.push((code, level));
        }
    }
    super::controls::set_analog(&stick.levels);
}

// ---------------------------------------------------------------------------------------------
// Drawing. A handful of nodes created once; the stick only moves and fades them.
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
pub struct StickRoot;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum StickPart {
    Hint,
    Base,
    Dead,
    Knob,
    Heading,
}

const ACCENT: Color = Color::srgba(0.55, 0.88, 1.0, 1.0);
const NOSE: Color = Color::srgba(1.0, 0.62, 0.2, 1.0);

fn circle(cx: f32, cy: f32, r: f32) -> (Val, Val, Val, Val) {
    (
        Val::Px(cx - r),
        Val::Px(cy - r),
        Val::Px(r * 2.0),
        Val::Px(r * 2.0),
    )
}

fn part_node(cx: f32, cy: f32, r: f32, border: f32) -> Node {
    let (left, top, width, height) = circle(cx, cy, r);
    Node {
        position_type: PositionType::Absolute,
        left,
        top,
        width,
        height,
        border: UiRect::all(Val::Px(border)),
        border_radius: BorderRadius::all(Val::Px(r)),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

pub fn draw(
    mut commands: Commands,
    surface: Res<super::controls::Surface>,
    root: Query<Entity, With<StickRoot>>,
    mut parts: Query<(
        &StickPart,
        &mut Node,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut texts: Query<&mut TextColor, With<StickHintText>>,
) {
    let want = surface.visible() && surface.stick.map.is_some() && !surface.editing();
    let have = root.single().is_ok();
    if want != have {
        for e in &root {
            commands.entity(e).despawn();
        }
        if want {
            spawn(&mut commands);
        }
        return;
    }
    if !want {
        return;
    }
    let window = surface.window();
    let r = StickState::radius(window);
    let state = &surface.stick;
    let idle = [window[0] * 0.80, window[1] * 0.64];
    let (origin, offset, active) = match &state.active {
        Some((_, s)) => (s.origin, s.offset(), true),
        None => (idle, [0.0, 0.0], false),
    };
    let heading = state.heading.unwrap_or([0.0, -1.0]);
    for (part, mut node, mut bg, mut border) in &mut parts {
        let (cx, cy, radius, fill, line) = match part {
            StickPart::Hint => (
                idle[0],
                idle[1],
                r,
                Color::NONE,
                if active {
                    Color::NONE
                } else {
                    ACCENT.with_alpha(0.16)
                },
            ),
            StickPart::Base => (
                origin[0],
                origin[1],
                r,
                if active {
                    ACCENT.with_alpha(0.07)
                } else {
                    Color::NONE
                },
                if active {
                    ACCENT.with_alpha(0.5)
                } else {
                    Color::NONE
                },
            ),
            StickPart::Dead => (
                origin[0],
                origin[1],
                r * arena_input::stick::DEAD_ZONE,
                Color::NONE,
                if active {
                    ACCENT.with_alpha(0.28)
                } else {
                    Color::NONE
                },
            ),
            StickPart::Knob => (
                origin[0] + offset[0],
                origin[1] + offset[1],
                r * 0.34,
                if active {
                    ACCENT.with_alpha(0.42)
                } else {
                    Color::NONE
                },
                if active {
                    ACCENT.with_alpha(0.9)
                } else {
                    Color::NONE
                },
            ),
            StickPart::Heading => (
                origin[0] + heading[0] * r * 0.9,
                origin[1] + heading[1] * r * 0.9,
                (r * 0.07).max(4.0),
                if active {
                    NOSE.with_alpha(0.95)
                } else {
                    Color::NONE
                },
                Color::NONE,
            ),
        };
        let (left, top, width, height) = circle(cx, cy, radius);
        if node.left != left {
            node.left = left;
        }
        if node.top != top {
            node.top = top;
        }
        if node.width != width {
            node.width = width;
            node.height = height;
            node.border_radius = BorderRadius::all(Val::Px(radius));
        }
        if bg.0 != fill {
            bg.0 = fill;
        }
        let line = BorderColor::all(line);
        if *border != line {
            *border = line;
        }
    }
    for mut color in &mut texts {
        let want = if active {
            Color::NONE
        } else {
            ACCENT.with_alpha(0.3)
        };
        if color.0 != want {
            color.0 = want;
        }
    }
}

#[derive(Component)]
pub struct StickHintText;

fn spawn(commands: &mut Commands) {
    commands
        .spawn((
            StickRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(998),
            bevy::picking::Pickable::IGNORE,
        ))
        .with_children(|p| {
            for part in [
                StickPart::Hint,
                StickPart::Base,
                StickPart::Dead,
                StickPart::Knob,
                StickPart::Heading,
            ] {
                let mut e = p.spawn((
                    part,
                    part_node(
                        0.0,
                        0.0,
                        10.0,
                        if part == StickPart::Heading { 0.0 } else { 2.0 },
                    ),
                    BackgroundColor(Color::NONE),
                    BorderColor::all(Color::NONE),
                    bevy::picking::Pickable::IGNORE,
                ));
                if part == StickPart::Hint {
                    e.with_children(|h| {
                        h.spawn((
                            StickHintText,
                            Text::new("DRIVE"),
                            TextFont {
                                font_size: FontSize::Px(12.0),
                                ..default()
                            },
                            TextColor(ACCENT.with_alpha(0.3)),
                        ));
                    });
                }
            }
        });
}
