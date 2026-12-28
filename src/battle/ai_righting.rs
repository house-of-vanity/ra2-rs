//! What a computer player does on its back, after `Invert` in the original's AI/Tactics.py.
use super::ai_controls::Intent;

/// Physics steps in one tick of the original's scripts, an eighth of a second (4010a8).
pub(super) const TICK: u32 = (0.125 / crate::STEP) as u32;
/// The scripts choose what to do once in 8 ticks. They stop the motors for the first of them.
pub(super) const THINK: u32 = 8 * TICK;

/// The one countdown that all moves of a robot share, in physics steps.
#[derive(Default)]
pub(super) struct Clock {
    step: u32,
    /// When the script last chose what to do.
    thought: u32,
}
impl Clock {
    /// The number of this tick, if the scripts act in this step. The very first only thinks.
    pub fn tick(&self) -> Option<u32> {
        (self.step > 0 && self.step.is_multiple_of(TICK)).then_some(self.step / TICK)
    }
    /// It chooses what to do in this step, after it has acted.
    pub fn thinks(&self) -> bool {
        self.step == self.thought || self.step - self.thought >= THINK
    }
    /// It chooses now, and then again after 8 ticks: its move has ended early.
    pub fn think(&mut self) {
        self.thought = self.step;
    }
    pub fn advance(&mut self) {
        self.step += 1;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Handler {
    /// Flipper, Chopper and Poker fire their weapons.
    Fire,
    /// Every other script drives in all eight directions in turn.
    Drive,
}

pub(super) struct Righting {
    handler: Option<Handler>,
    /// It was on its back at the last thought, and can't drive like that.
    pub over: bool,
    pub clock: Clock,
    /// How many ticks it has done this, also before another fall: the handler goes on from there.
    done: usize,
    intent: Intent,
}
impl Righting {
    pub fn new(bindings: &str, robot: &str) -> Self {
        Self {
            handler: handler(bindings, robot),
            over: false,
            clock: Clock::default(),
            done: 0,
            intent: Intent::default(),
        }
    }
    /// The handler does one tick. Returns how many it has done before.
    pub fn handle(&mut self) -> usize {
        self.done += 1;
        self.done - 1
    }
    /// The script presses its triggers in this step. That counts even if the robot is up again:
    /// a thought stops the motors, but takes no press back. Known after `update`.
    pub fn fires(&self) -> bool {
        self.intent.fire
    }
    /// Call once per physics step, last: it moves the clock on. While it returns something, the
    /// robot moves like that.
    pub fn update(&mut self, upside_down: bool) -> Option<Intent> {
        self.intent.fire = false;
        if let Some(handler) = self.handler.filter(|_| self.over)
            && self.clock.tick().is_some()
        {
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
            let done = self.handle();
            match handler {
                Handler::Fire => self.intent.fire = done.is_multiple_of(8),
                // Each direction has 4 ticks. The next thought cuts every second one short.
                Handler::Drive => {
                    let (forward, turn) = DIRECTIONS[done / 4 % 8];
                    self.intent = Intent {
                        forward,
                        turn,
                        fire: false,
                    };
                }
            }
        }
        if self.clock.thinks() {
            self.clock.think();
            self.over = upside_down && self.handler.is_some();
            (self.intent.forward, self.intent.turn) = (0., 0.);
        }
        self.clock.advance();
        self.handler.filter(|_| self.over).map(|_| self.intent)
    }
}

/// `None` for a robot that can drive upside down, and for one that no script knows.
fn handler(bindings: &str, robot: &str) -> Option<Handler> {
    let (class, arguments) = super::ai_engage::binding(bindings, robot)?;
    if arguments.replace(' ', "").contains("'invertible':True") {
        return None;
    }
    Some(match class {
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
        let mut scout = Righting::new(BINDINGS, "Scout");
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
    fn a_press_counts_even_if_the_robot_gets_up_in_the_same_tick() {
        for stays in [false, true] {
            let mut scout = Righting::new(BINDINGS, "Scout");
            // While it waited after its last weapon, it did one tick of this already.
            scout.handle();
            let mut shots = vec![];
            for step in 0..240 {
                let moves = scout.update(step < 120 || stays).is_some();
                assert_eq!(moves, step < 120 || stays, "{step}");
                shots.extend(scout.fires().then_some(step));
            }
            // The eighth tick after the first press is the one that thinks.
            assert_eq!(shots, [120], "{stays}");
        }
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
