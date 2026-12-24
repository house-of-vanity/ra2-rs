//! Gamepads for the joystick slots of a robot's wiring, as in the original game.
//!
//! The levels are read where keyboard keys are sampled, so the simulation, network and replay
//! see one kind of control level.
use bevy::{
    input::{
        InputSystems,
        gamepad::{Gamepad, GamepadAxis, GamepadButton},
    },
    prelude::*,
};
use ra2_formats::bot_input::{BotInput, JOYSTICK_INPUTS};
use std::sync::Mutex;

/// Level 0..=1 of every native joystick input of one pad.
pub type Levels = [f32; JOYSTICK_INPUTS];

/// The first native code of an axis and its positive direction. DirectInput counts down as +Y.
const AXES: [(usize, GamepadAxis, f32); 4] = [
    (0, GamepadAxis::LeftStickX, 1.0),
    (2, GamepadAxis::LeftStickY, -1.0),
    (6, GamepadAxis::RightStickX, 1.0),
    (8, GamepadAxis::RightStickY, -1.0),
];

/// The original sets it for every joystick axis (0x5d7620). DirectInput stretches the rest.
const DEAD_ZONE: f32 = 0.05;

/// Native codes that DirectInput reports for the buttons of an Xbox pad. The triggers are the
/// two halves of its Z axis.
const BUTTONS: [(usize, GamepadButton); 16] = [
    (4, GamepadButton::LeftTrigger2),
    (5, GamepadButton::RightTrigger2),
    (16, GamepadButton::South),
    (17, GamepadButton::East),
    (18, GamepadButton::West),
    (19, GamepadButton::North),
    (20, GamepadButton::LeftTrigger),
    (21, GamepadButton::RightTrigger),
    (22, GamepadButton::Select),
    (23, GamepadButton::Start),
    (24, GamepadButton::LeftThumb),
    (25, GamepadButton::RightThumb),
    (48, GamepadButton::DPadUp),
    (49, GamepadButton::DPadRight),
    (50, GamepadButton::DPadDown),
    (51, GamepadButton::DPadLeft),
];

fn read(pad: &Gamepad) -> Levels {
    let mut levels = [0.0; JOYSTICK_INPUTS];
    for (code, axis, sign) in AXES {
        let value = pad.get(axis).unwrap_or(0.0) * sign;
        let level = |value: f32| ((value - DEAD_ZONE) / (1.0 - DEAD_ZONE)).max(0.0);
        levels[code] = level(value);
        levels[code + 1] = level(-value);
    }
    for (code, button) in BUTTONS {
        levels[code] = pad.get(button).unwrap_or(0.0);
    }
    levels
}

struct State {
    /// Pads by native joystick index. A pad that disconnects keeps its place until another one
    /// takes it.
    pads: Vec<(Entity, Levels)>,
    pressed: Option<BotInput>,
}

static STATE: Mutex<State> = Mutex::new(State {
    pads: Vec::new(),
    pressed: None,
});

/// Level 0..=1 of a joystick slot.
pub fn level(device: usize, code: usize) -> f32 {
    STATE
        .lock()
        .ok()
        .and_then(|s| s.pads.get(device).map(|(_, levels)| levels[code]))
        .unwrap_or(0.0)
}

/// The pad input that left its resting position this frame, for the Wiring dialog.
pub fn just_pressed() -> Option<BotInput> {
    STATE.lock().ok()?.pressed
}

pub struct GamepadPlugin;

impl Plugin for GamepadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreUpdate, update.after(InputSystems));
    }
}

pub fn update(pads: Query<(Entity, &Gamepad)>) {
    let Ok(mut s) = STATE.lock() else { return };
    let mut strongest = 0.0;
    let mut pressed = None;
    for (device, (entity, levels)) in s.pads.iter_mut().enumerate() {
        let now = pads.get(*entity).map_or([0.0; _], |(_, pad)| read(pad));
        for (code, (now, before)) in now.iter().zip(&*levels).enumerate() {
            if *before == 0.0 && *now > strongest {
                strongest = *now;
                pressed = Some(BotInput::Joystick { device, code });
            }
        }
        *levels = now;
    }
    s.pressed = pressed;
    for (entity, pad) in &pads {
        if s.pads.iter().any(|(known, _)| *known == entity) {
            continue;
        }
        let new = (entity, read(pad));
        match s.pads.iter_mut().find(|(old, _)| !pads.contains(*old)) {
            Some(free) => *free = new,
            None => s.pads.push(new),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use arena_core::{
        mechanism::{Command, Controls},
        robot::{ControlBinding, Controller, RobotDefinition},
    };
    use bevy::input::{
        InputPlugin,
        gamepad::{GamepadConnection, GamepadConnectionEvent, GamepadInput},
    };

    /// The pads are one state per process, so tests that read it take turns.
    pub(crate) static TURN: Mutex<()> = Mutex::new(());

    pub(crate) fn app_with_pad() -> (App, Entity) {
        STATE.lock().unwrap().pads.clear();
        let mut app = App::new();
        app.add_plugins((InputPlugin, GamepadPlugin));
        let pad = app.world_mut().spawn_empty().id();
        connect(&mut app, pad);
        (app, pad)
    }

    pub(crate) fn connect(app: &mut App, pad: Entity) {
        let connected = GamepadConnection::Connected {
            name: "Pad".into(),
            vendor_id: None,
            product_id: None,
        };
        connection(app, pad, connected);
    }

    pub(crate) fn connection(app: &mut App, gamepad: Entity, connection: GamepadConnection) {
        app.world_mut().write_message(GamepadConnectionEvent {
            gamepad,
            connection,
        });
        app.update();
    }

    /// Sets one stick axis or analog button and runs a frame.
    pub(crate) fn set(app: &mut App, pad: Entity, input: impl Into<GamepadInput>, value: f32) {
        let mut pad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        pad.analog_mut().set(input.into(), value);
        app.update();
    }

    /// Kind, input records and the action each input triggers on the control's own motor.
    type Control<'a> = (u32, &'a [[i32; 4]], &'a [&'a str]);

    /// A robot with one motor per control, saved to BOT bytes and read back.
    pub(crate) fn wired(controls: &[Control]) -> RobotDefinition {
        let mut robot = arena_core::editor::Workshop::new().robot;
        robot.chassis.bottom = arena_core::editor::chassis::rectangle(600., 600.);
        robot.chassis.top = robot.chassis.bottom.clone();
        arena_core::editor::chassis::rebuild(&mut robot.chassis).unwrap();
        for (i, (kind, keys, actions)) in controls.iter().enumerate() {
            let mut motor = robot.components[0].clone();
            motor.parent = Some(0);
            motor.class = "SpinMotor".into();
            motor.definition = "Components\\motor.txt".into();
            robot.components.push(motor);
            let position = [i as i32, 0];
            robot.controllers.push(Controller {
                name: format!("Name: {i}"),
                position,
                kind: *kind,
                keys: keys.iter().map(|k| k.to_vec()).collect(),
            });
            for (key, action) in actions.iter().enumerate() {
                robot.bindings.push(ControlBinding {
                    component: i + 1,
                    action: (*action).into(),
                    controller: position,
                    key,
                });
            }
        }
        ra2_formats::bot::decode(&ra2_formats::bot::encode(&robot).unwrap()).unwrap()
    }

    #[test]
    fn pad_bindings_saved_in_a_bot_drive_analog_switch_and_button_controls() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let robot = wired(&[
            (
                1,
                &[[1, 0, 3, 0], [1, 0, 2, 0]],
                &["Spin Clockwise", "Spin Counter-clockwise"],
            ),
            (2, &[[1, 0, 16, 0]], &["Spin Clockwise"]),
            (4, &[[1, 0, 5, 0]], &["Fire"]),
        ]);
        let (mut app, pad) = app_with_pad();
        let mut controls = Controls::default();
        let mut with = |input: GamepadInput, value| -> Vec<Command> {
            set(&mut app, pad, input, value);
            let keys = ButtonInput::<KeyCode>::default();
            let samples = crate::editor::controls::samples(&robot, &keys, true);
            controls.evaluate(&robot, &samples)
        };
        let stick = GamepadInput::Axis(GamepadAxis::LeftStickY);
        let half = with(stick, 0.525)[1].drive;
        assert!((half - 0.5).abs() < 1e-3, "half a stick gave {half}");
        assert_eq!(with(stick, -1.0)[1].drive, -1.0);
        assert_eq!(with(stick, 0.04)[1].drive, 0.0, "no dead zone");

        let switch = GamepadInput::Button(GamepadButton::South);
        assert_eq!(with(switch, 1.0)[2].drive, 1.0);
        assert_eq!(with(switch, 0.0)[2].drive, 1.0);
        assert_eq!(with(switch, 1.0)[2].drive, 0.0);

        let button = GamepadInput::Button(GamepadButton::RightTrigger2);
        assert!(with(button, 1.0)[3].fire);
        assert!(!with(button, 1.0)[3].fire, "fired twice");
    }

    #[test]
    fn capture_reports_every_input_once_and_only_when_it_leaves_rest() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (mut app, pad) = app_with_pad();
        assert_eq!(just_pressed(), None);
        let axes = AXES.iter().flat_map(|&(code, axis, sign)| {
            [(code, sign), (code + 1, -sign)].map(|(c, v)| (c, GamepadInput::Axis(axis), v))
        });
        let buttons = BUTTONS
            .iter()
            .map(|&(code, button)| (code, GamepadInput::Button(button), 1.0));
        for (code, input, value) in axes.chain(buttons) {
            set(&mut app, pad, input, value);
            let expected = BotInput::Joystick { device: 0, code };
            assert_eq!(just_pressed(), Some(expected));
            app.update();
            assert_eq!(just_pressed(), None, "{code} was captured while held");
            set(&mut app, pad, input, 0.0);
            assert_eq!(just_pressed(), None, "{code} was captured on release");
        }
    }

    #[test]
    fn a_pad_keeps_its_number_when_others_come_and_go() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let a = GamepadButton::South;
        let levels = || [level(0, 16), level(1, 16)];
        let (mut app, first) = app_with_pad();
        let [second, third] = [(); 2].map(|()| app.world_mut().spawn_empty().id());
        connect(&mut app, second);
        set(&mut app, first, a, 1.0);
        assert_eq!(levels(), [1.0, 0.0]);

        connection(&mut app, first, GamepadConnection::Disconnected);
        set(&mut app, second, a, 1.0);
        assert_eq!(levels(), [0.0, 1.0]);
        connect(&mut app, first);
        assert_eq!(levels(), [0.0, 1.0]);

        // A different pad replaces the first for good.
        connection(&mut app, first, GamepadConnection::Disconnected);
        connect(&mut app, third);
        set(&mut app, third, a, 1.0);
        connect(&mut app, first);
        assert_eq!(levels(), [1.0, 1.0]);
    }
}
