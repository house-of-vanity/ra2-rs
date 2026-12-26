//! What a computer player does on its back, after `Invert` in the original's AI/Tactics.py.
use super::ai_controls::Intent;

/// Physics steps in one tick of the original's scripts, an eighth of a second (4010a8).
const TICK: u32 = (0.125 / crate::STEP) as u32;
/// The scripts choose what to do once in 8 ticks. They stop the motors for the first of them.
const THINK: u32 = 8 * TICK;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handler {
    /// Flipper, Chopper and Poker fire their weapons.
    Fire,
    /// Every other script drives in all eight directions in turn.
    Drive,
}

pub(super) struct Righting {
    handler: Option<Handler>,
    over: bool,
    /// Steps since the last thought.
    step: u32,
    /// Where to go on in the list of directions, also after another fall.
    direction: usize,
}
impl Righting {
    pub fn new(bindings: &str, robot: &str) -> Self {
        Self {
            handler: handler(bindings, robot),
            over: false,
            step: 0,
            direction: 0,
        }
    }
    /// Call once per physics step. While it returns something, the robot does nothing else.
    pub fn update(&mut self, upside_down: bool) -> Option<Intent> {
        let step = self.step;
        self.step = (step + 1) % THINK;
        if step == 0 {
            self.over = upside_down;
        }
        let handler = self.handler.filter(|_| self.over)?;
        if step < TICK {
            return Some(Intent::default());
        }
        Some(match handler {
            Handler::Fire => Intent {
                fire: step == TICK,
                ..Default::default()
            },
            Handler::Drive => {
                const DIRECTIONS: [(f32, f32); 8] = [
                    (1., 1.),
                    (0., 1.),
                    (-1., 1.),
                    (1., 0.),
                    (-1., 0.),
                    (1., -1.),
                    (0., -1.),
                    (-1., -1.),
                ];
                // Each direction has 4 ticks. The next thought cuts every second one short.
                let (forward, turn) = DIRECTIONS[self.direction];
                if step == 5 * TICK - 1 || step == THINK - 1 {
                    self.direction = (self.direction + 1) % DIRECTIONS.len();
                }
                Intent {
                    forward,
                    turn,
                    fire: false,
                }
            }
        })
    }
}

/// `None` for a robot that can drive upside down, and for one that no script knows.
fn handler(bindings: &str, robot: &str) -> Option<Handler> {
    let line = bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
        .find(|line| {
            let name = line.split('"').nth(1);
            name.is_some_and(|name| name.eq_ignore_ascii_case(robot))
        })?;
    if line.replace(' ', "").contains("'invertible':True") {
        return None;
    }
    Some(match line.split('"').nth(3)? {
        "Flipper" | "Chopper" | "Poker" => Handler::Fire,
        _ => Handler::Drive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BINDINGS: &str = r#"
        list.append( ("Scout", "Flipper", { 'topspeed' : 12.0, 'weapons': (9,) }) )
        #list.append( ("Razor", "Flipper", {}) )
        list.append( ("Razor", "Rammer", { 'nose': math.pi }) )
        list.append( ("Ronin", "Rammer", { 'radius': 1.5, 'invertible' : True }) )"#;

    #[test]
    fn a_weapon_fires_once_a_second_until_the_robot_is_upright() {
        let mut scout = Righting::new(BINDINGS, "scout");
        // Going over is noticed at the next thought, up to a second later.
        assert!(scout.update(false).is_none());
        let noticed = (1..).find(|_| scout.update(true).is_some());
        assert_eq!(noticed, Some(120));
        let mut shots = vec![];
        for step in 121..360 {
            let intent = scout.update(true).unwrap();
            assert_eq!((intent.forward, intent.turn), (0., 0.));
            if intent.fire {
                shots.push(step);
            }
        }
        assert_eq!(shots, [135, 255]);
        assert!(scout.update(false).is_none());
    }
    #[test]
    fn other_robots_try_eight_directions_and_stop_at_each_thought() {
        let mut razor = Righting::new(BINDINGS, "Razor");
        // Steps in a row with the same direction.
        let mut drive = |seconds: u32| {
            let mut runs: Vec<((f32, f32), u32)> = vec![];
            for _ in 0..120 * seconds {
                let intent = razor.update(true).unwrap();
                assert!(!intent.fire);
                let now = (intent.forward, intent.turn);
                match runs.last_mut() {
                    Some((last, steps)) if *last == now => *steps += 1,
                    _ => runs.push((now, 1)),
                }
            }
            runs
        };
        let first = drive(1);
        assert_eq!(first, [((0., 0.), 15), ((1., 1.), 60), ((0., 1.), 45)]);
        let rest = drive(3);
        let mut tried: Vec<_> = first.iter().chain(&rest).map(|(d, _)| *d).collect();
        tried.retain(|d| *d != (0., 0.));
        assert_eq!(tried.len(), 8);
        for (i, direction) in tried.iter().enumerate() {
            assert!(!tried[..i].contains(direction), "{direction:?} twice");
        }
        // The fifth second starts over.
        assert_eq!(drive(1), first);
    }
    #[test]
    fn after_another_fall_the_directions_go_on() {
        let mut razor = Righting::new(BINDINGS, "Razor");
        let mut second = |over| (0..120).filter_map(|_| razor.update(over)).last();
        assert_eq!(second(true).map(|i| (i.forward, i.turn)), Some((0., 1.)));
        assert!(second(false).is_none());
        assert_eq!(second(true).map(|i| (i.forward, i.turn)), Some((1., 0.)));
    }
    #[test]
    fn robots_that_drive_upside_down_and_unknown_ones_carry_on() {
        for robot in ["Ronin", "C.R.U.S.H."] {
            assert!(Righting::new(BINDINGS, robot).update(true).is_none());
        }
    }
}
