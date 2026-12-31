//! Live robot state. Editing documents and saved BOT data never carry simulation state.
use crate::{JointKind, Mat4, Quat, Vec3, robot::RobotDefinition};

#[derive(Clone, Debug)]
pub struct RigBody {
    pub name: String,
    pub frame: Mat4,
    pub mass: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActuatorKind {
    Spin,
    Servo,
    Burst,
    Piston,
    BurstPiston,
    Steering,
    Passive,
}
#[derive(Clone, Debug)]
pub struct RigJoint {
    pub component: usize,
    pub parent: usize,
    pub child: usize,
    pub anchor: Vec3,
    pub axis: Vec3,
    /// Authored orientation of the output body in assembly coordinates.
    pub child_rotation: Quat,
    pub kind: ActuatorKind,
    pub motion: JointKind,
    pub limits: Option<[f32; 2]>,
    pub speed: f32,
    pub return_speed: f32,
    pub force: f32,
    pub burst_force: f32,
    pub electricity: f32,
    pub air: f32,
    pub start: f32,
    pub stop: f32,
}
#[derive(Clone, Debug, Default)]
pub struct Rig {
    pub bodies: Vec<RigBody>,
    /// Body carrying the fixed/input frame of each component.
    pub component_bodies: Vec<usize>,
    /// Body owning each attachment point, including moving output sockets.
    pub attachment_bodies: Vec<Vec<usize>>,
    /// For each component, the rigid body owning each model object.
    pub objects: Vec<Vec<usize>>,
    pub joints: Vec<RigJoint>,
    pub electrical: Reservoir,
    pub pneumatic: Reservoir,
    pub control_board: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Reservoir {
    pub capacity: f32,
    pub remaining: f32,
    pub max_rate: f32,
}
impl Reservoir {
    pub fn fraction(&self) -> f32 {
        if self.capacity > 0.0 {
            (self.remaining / self.capacity).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
    pub fn consume(&mut self, demand: f32, dt: f32) -> f32 {
        if demand <= 0.0 {
            return 1.0;
        }
        let rate = demand.min(self.max_rate).min(self.remaining / dt.max(1e-6));
        self.remaining = (self.remaining - rate * dt).max(0.0);
        (rate / demand).clamp(0.0, 1.0)
    }
    pub fn refill(&mut self) {
        self.remaining = self.capacity;
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Command {
    pub drive: f32,
    pub steer: f32,
    pub fire: bool,
}
#[derive(Default, Clone)]
pub struct Controls {
    previous: Vec<Vec<f32>>,
    switches: Vec<Vec<f32>>,
    toggles: Vec<bool>,
    binding_previous: Vec<bool>,
}
/// Complete state of native switches and per-binding edges for authoritative rollback.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ControlsSnapshot {
    pub previous: Vec<Vec<f32>>,
    pub switches: Vec<Vec<f32>>,
    pub toggles: Vec<bool>,
    pub binding_previous: Vec<bool>,
}
impl ControlsSnapshot {
    pub fn valid(&self) -> bool {
        self.previous.len() <= 128
            && self.previous.len() == self.switches.len()
            && self
                .previous
                .iter()
                .zip(&self.switches)
                .all(|(p, s)| p.len() == s.len())
            && self.previous.iter().map(Vec::len).sum::<usize>() <= 128
            && self.switches.iter().map(Vec::len).sum::<usize>() <= 128
            && self.toggles.len() <= 4096
            && self.binding_previous.len() == self.toggles.len()
            && self
                .previous
                .iter()
                .chain(&self.switches)
                .flatten()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
    }
}
impl Controls {
    fn prepare(&mut self, robot: &RobotDefinition) {
        if self.previous.len() != robot.controllers.len()
            || self
                .previous
                .iter()
                .zip(&robot.controllers)
                .any(|(row, c)| row.len() != c.keys.len())
        {
            self.previous = robot
                .controllers
                .iter()
                .map(|c| vec![0.; c.keys.len()])
                .collect();
            self.switches = self.previous.clone();
        }
        self.toggles.resize(robot.bindings.len(), false);
        self.binding_previous.resize(robot.bindings.len(), false);
    }
    pub fn snapshot(&self) -> ControlsSnapshot {
        ControlsSnapshot {
            previous: self.previous.clone(),
            switches: self.switches.clone(),
            toggles: self.toggles.clone(),
            binding_previous: self.binding_previous.clone(),
        }
    }
    pub fn restore(&mut self, s: &ControlsSnapshot) -> Result<(), String> {
        if !s.valid() {
            return Err("Invalid native controls checkpoint".into());
        }
        self.previous = s.previous.clone();
        self.switches = s.switches.clone();
        self.toggles = s.toggles.clone();
        self.binding_previous = s.binding_previous.clone();
        Ok(())
    }
    /// Preserve lost short presses without evaluating a controller twice. A replay
    /// restores both this state and the acknowledged edge counters before stepping.
    pub fn evaluate_wire(
        &mut self,
        robot: &RobotDefinition,
        levels: &[u8],
        edges: &[u32],
        seen: &mut Vec<u32>,
    ) -> Vec<Command> {
        self.prepare(robot);
        let mut samples = Vec::with_capacity(robot.controllers.len());
        let mut flat = 0;
        seen.resize(robot.controllers.iter().map(|c| c.keys.len()).sum(), 0);
        for (ci, c) in robot.controllers.iter().enumerate() {
            let mut row = Vec::with_capacity(c.keys.len());
            for key in 0..c.keys.len() {
                let presses = edges
                    .get(flat)
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(seen[flat]);
                let mut level = levels.get(flat).copied().unwrap_or(0) as f32 / 255.;
                if presses > 0 {
                    // evaluate() handles the final edge. Preserve parity of any
                    // earlier presses whose individual commands were lost.
                    if c.kind == 2 && presses % 2 == 0 {
                        self.switches[ci][key] = 1. - self.switches[ci][key];
                    }
                    if let Some(previous) = self.previous.get_mut(ci).and_then(|v| v.get_mut(key)) {
                        *previous = 0.;
                    }
                    for (bi, b) in robot.bindings.iter().enumerate() {
                        if b.controller == c.position
                            && b.key == key
                            && let Some(previous) = self.binding_previous.get_mut(bi)
                        {
                            *previous = false;
                            if c.kind != 2 && b.action.starts_with("On/Off") && presses % 2 == 0 {
                                self.toggles[bi] = !self.toggles[bi];
                            }
                        }
                    }
                    level = level.max(1.);
                }
                seen[flat] = seen[flat].max(edges.get(flat).copied().unwrap_or(0));
                row.push(level);
                flat += 1;
            }
            samples.push(row);
        }
        self.evaluate(robot, &samples)
    }

    /// Samples are indexed by controller, then native input slot. Axis values are 0..1.
    pub fn evaluate(&mut self, robot: &RobotDefinition, samples: &[Vec<f32>]) -> Vec<Command> {
        self.prepare(robot);
        let mut result = vec![Command::default(); robot.components.len()];
        let mut values = self.previous.clone();
        for (i, c) in robot.controllers.iter().enumerate() {
            for (k, output) in values[i].iter_mut().enumerate() {
                let value = samples
                    .get(i)
                    .and_then(|s| s.get(k))
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                if c.kind == 2 && value > 0.5 && self.previous[i][k] <= 0.5 {
                    self.switches[i][k] = 1.0 - self.switches[i][k];
                }
                *output = if c.kind == 2 {
                    self.switches[i][k]
                } else {
                    value
                };
                self.previous[i][k] = value;
            }
        }
        for (i, b) in robot.bindings.iter().enumerate() {
            let Some(c) = robot
                .controllers
                .iter()
                .position(|c| c.position == b.controller)
            else {
                continue;
            };
            let value = values
                .get(c)
                .and_then(|v| v.get(b.key))
                .copied()
                .unwrap_or(0.0);
            let down = value > 0.5;
            let edge = down && !self.binding_previous[i];
            self.binding_previous[i] = down;
            let Some(command) = result.get_mut(b.component) else {
                continue;
            };
            let mut value = value;
            if b.action.starts_with("On/Off") && robot.controllers[c].kind != 2 {
                if edge {
                    self.toggles[i] = !self.toggles[i];
                }
                value = f32::from(self.toggles[i]);
            }
            match b.action.as_str() {
                "Spin Clockwise" | "On/Off Clockwise" | "Forward" | "Extend" => {
                    command.drive += value
                }
                "Spin Counter-clockwise" | "On/Off Counter-clockwise" | "Backward" | "Retract" => {
                    command.drive -= value
                }
                "Left" => command.steer += value,
                "Right" => command.steer -= value,
                "Fire" | "Activate" => command.fire |= edge,
                _ => (),
            }
        }
        for c in &mut result {
            c.drive = c.drive.clamp(-1.0, 1.0);
            c.steer = c.steer.clamp(-1.0, 1.0);
        }
        result
    }
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct ActuatorState {
    pub position: f32,
    pub burst_time: f32,
    pub initialized: bool,
    pub returning: bool,
}
impl ActuatorState {
    /// Target position, target velocity, activity. Burst returns without another key press.
    pub fn step(
        &mut self,
        joint: &RigJoint,
        command: Command,
        dt: f32,
        measured: Option<f32>,
    ) -> (Option<f32>, f32, f32) {
        if !self.initialized {
            self.position = joint.start;
            self.initialized = true;
        }
        match joint.kind {
            ActuatorKind::Servo if joint.limits.is_none() => {
                (None, command.drive * joint.speed, command.drive.abs())
            }
            ActuatorKind::Spin => (
                None,
                command.drive * joint.speed,
                command.drive.abs().max(command.steer.abs()),
            ),
            ActuatorKind::Steering => (Some(command.steer * 0.6), 0.0, command.steer.abs()),
            ActuatorKind::Servo | ActuatorKind::Piston => {
                self.position += command.drive * joint.speed * dt;
                if let Some([min, max]) = joint.limits {
                    self.position = self.position.clamp(min, max);
                }
                (Some(self.position), 0.0, command.drive.abs())
            }
            ActuatorKind::Burst | ActuatorKind::BurstPiston => {
                let now = measured.unwrap_or(self.position);
                self.stroke(joint, command.fire, dt, now)
            }
            ActuatorKind::Passive => (None, 0.0, 0.0),
        }
    }
    /// 446670 and 448650. A stroke lasts its whole time, however early the weapon is at its end. An
    /// electric one is held there meanwhile. Then it returns, for as long as that takes.
    fn stroke(
        &mut self,
        joint: &RigJoint,
        fire: bool,
        dt: f32,
        now: f32,
    ) -> (Option<f32>, f32, f32) {
        /// The original looks at its weapons 30 times a second.
        const LOOK: f32 = 1. / 30.;
        let looks = |time: f32| (time / LOOK - 0.01).ceil();
        let electric = joint.kind == ActuatorKind::Burst;
        let moved = (now - self.position).abs();
        if self.burst_time <= 0. {
            if fire {
                // A piston's 0.25 s start with a look, so 7 are left.
                self.burst_time = if electric { 0.6 } else { 7. * LOOK };
                self.returning = false;
                self.position = joint.start;
            }
        } else {
            let left = looks(self.burst_time - dt);
            let look = left < looks(self.burst_time);
            self.burst_time -= dt;
            let end = if self.returning {
                joint.start
            } else {
                joint.stop
            };
            let there = look && (end - now).abs() < 0.05;
            if there {
                self.position = now;
            }
            if self.returning && there {
                self.returning = false;
                self.burst_time = 0.;
            } else if left <= 0. {
                // On the way back, the time only counts to the next look.
                if !self.returning {
                    self.returning = true;
                    self.position = joint.start;
                }
                self.burst_time = LOOK;
            }
        }
        let striking = self.burst_time > 0. && !self.returning;
        let way = (joint.stop - joint.start).signum();
        let (target, velocity) = if striking {
            (joint.stop, way * joint.speed)
        } else {
            (joint.start, -way * joint.return_speed)
        };
        let activity = if electric {
            f32::from(striking)
        } else {
            // Air use follows displaced piston volume, not the time spent
            // waiting at a stop or stalled under load.
            if self.burst_time > 0. {
                self.position = now;
            }
            (moved / (dt.max(1e-6) * velocity.abs().max(0.1))).clamp(0., 1.)
        };
        (Some(target), velocity, activity)
    }
    /// A burst weapon that stands still at `position`: at home, or at the end of an electric stroke.
    pub fn held(&self, joint: &RigJoint) -> bool {
        self.burst_time <= 0.
            || (joint.kind == ActuatorKind::Burst
                && !self.returning
                && self.position != joint.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservoir_limits_rate_and_depletion() {
        let mut r = Reservoir {
            capacity: 10.0,
            remaining: 10.0,
            max_rate: 3.0,
        };
        assert_eq!(r.consume(6.0, 2.0), 0.5);
        assert_eq!(r.remaining, 4.0);
        assert!((r.consume(6.0, 2.0) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(r.remaining, 0.0);
        assert_eq!(r.consume(6.0, 1.0), 0.0);
        r.refill();
        assert_eq!(r.fraction(), 1.0);
    }
    #[test]
    fn analog_switch_and_action_toggles_use_edges() {
        use crate::robot::{ControlBinding, Controller};
        let mut r = crate::editor::Workshop::new().robot;
        r.controllers.push(Controller {
            name: "Drive".into(),
            position: [0, 0],
            kind: 1,
            keys: vec![vec![], vec![]],
        });
        r.bindings.push(ControlBinding {
            component: 0,
            action: "Spin Clockwise".into(),
            controller: [0, 0],
            key: 0,
        });
        r.bindings.push(ControlBinding {
            component: 0,
            action: "Spin Counter-clockwise".into(),
            controller: [0, 0],
            key: 1,
        });
        let mut c = Controls::default();
        assert_eq!(c.evaluate(&r, &[vec![1.0, 1.0]])[0].drive, 0.0);
        assert_eq!(c.evaluate(&r, &[vec![0.5, 0.0]])[0].drive, 0.5);
        r.controllers[0].kind = 2;
        c = Controls::default();
        assert_eq!(c.evaluate(&r, &[vec![1.0, 0.0]])[0].drive, 1.0);
        assert_eq!(c.evaluate(&r, &[vec![1.0, 0.0]])[0].drive, 1.0);
        c.evaluate(&r, &[vec![0.0, 0.0]]);
        assert_eq!(c.evaluate(&r, &[vec![1.0, 0.0]])[0].drive, 0.0);
    }
}

#[cfg(test)]
mod actuator_tests {
    use super::*;
    fn joint(kind: ActuatorKind) -> RigJoint {
        RigJoint {
            component: 0,
            parent: 0,
            child: 1,
            anchor: Vec3::ZERO,
            axis: Vec3::X,
            child_rotation: Quat::IDENTITY,
            kind,
            motion: JointKind::Slider { limits: [0.0, 1.0] },
            limits: Some([0.0, 1.0]),
            speed: 1.0,
            return_speed: 1.0,
            force: 20.0,
            burst_force: 80.0,
            electricity: 0.0,
            air: 10.0,
            start: 0.0,
            stop: 1.0,
        }
    }
    #[test]
    fn a_piston_keeps_its_range() {
        let j = joint(ActuatorKind::Piston);
        let mut s = ActuatorState::default();
        for _ in 0..20 {
            s.step(
                &j,
                Command {
                    drive: 1.0,
                    ..Default::default()
                },
                0.1,
                None,
            );
        }
        assert_eq!(s.position, 1.0);
    }
    /// Steps of 1/120 s with the weapon at `at` after so many; fires at first and then as often as told.
    fn stroke(
        kind: ActuatorKind,
        steps: usize,
        again: Option<usize>,
        at: impl Fn(usize) -> f32,
    ) -> Vec<(bool, bool, f32)> {
        let joint = joint(kind);
        let mut state = ActuatorState::default();
        (0..steps)
            .map(|step| {
                let command = Command {
                    fire: step == 0 || again.is_some_and(|n| step % n == 0),
                    ..Default::default()
                };
                state.step(&joint, command, 1. / 120., Some(at(step)));
                (
                    state.burst_time > 0. && !state.returning,
                    state.held(&joint),
                    state.position,
                )
            })
            .collect()
    }
    #[test]
    fn a_stroke_lasts_its_time_however_far_the_weapon_gets() {
        for (kind, time) in [(ActuatorKind::Burst, 72), (ActuatorKind::BurstPiston, 28)] {
            for reached in [0.5, 1.] {
                let once = stroke(kind, 200, None, |step| if step < 6 { 0. } else { reached });
                let striking = once.iter().take_while(|s| s.0).count();
                assert!((time - 1..=time).contains(&striking), "{striking}");
                // Not home, so not ready for another stroke. More presses change nothing.
                assert!(once[striking..].iter().all(|s| !s.0 && !s.1));
                let often = stroke(
                    kind,
                    200,
                    Some(15),
                    |step| if step < 6 { 0. } else { reached },
                );
                assert_eq!(once, often);
            }
        }
    }
    #[test]
    fn a_weapon_is_held_at_the_end_of_an_electric_stroke_and_at_home() {
        let at = |step| match step {
            0..12 => 0.5,
            12..100 => 0.98,
            _ => 0.03,
        };
        let steps = stroke(ActuatorKind::Burst, 120, None, at);
        assert!(steps[..12].iter().all(|s| !s.1));
        assert!(steps[16..70].iter().all(|s| s.1 && s.2 == 0.98));
        assert!(steps[73..100].iter().all(|s| !s.1));
        assert!(steps[105..].iter().all(|s| s.1 && s.2 == 0.03));
        let steps = stroke(ActuatorKind::BurstPiston, 120, None, at);
        assert!(steps[..100].iter().all(|s| !s.1));
        assert!(steps[105..].iter().all(|s| s.1));
    }
}
#[cfg(test)]
mod rollback_controls_tests {
    use super::*;
    use crate::robot::{ControlBinding, Controller};
    #[test]
    fn switch_state_and_lost_short_presses_survive_restore_without_duplicate_fire() {
        let mut r = crate::editor::Workshop::new().robot;
        r.controllers.push(Controller {
            name: "Switch".into(),
            position: [0, 0],
            kind: 2,
            keys: vec![vec![]],
        });
        r.controllers.push(Controller {
            name: "Burst".into(),
            position: [1, 0],
            kind: 1,
            keys: vec![vec![]],
        });
        r.bindings.push(ControlBinding {
            component: 0,
            controller: [0, 0],
            key: 0,
            action: "Spin Clockwise".into(),
        });
        r.bindings.push(ControlBinding {
            component: 0,
            controller: [1, 0],
            key: 0,
            action: "Fire".into(),
        });
        let mut c = Controls::default();
        let mut edges = vec![];
        let command = c.evaluate_wire(&r, &[0, 0], &[1, 1], &mut edges)[0];
        assert_eq!(command.drive, 1.);
        assert!(command.fire);
        let checkpoint = c.snapshot();
        let acknowledged = edges.clone();
        assert!(!c.evaluate_wire(&r, &[0, 0], &[1, 1], &mut edges)[0].fire);
        let expected = c.evaluate_wire(&r, &[0, 0], &[2, 2], &mut edges)[0];
        assert_eq!(expected.drive, 0.);
        assert!(expected.fire);
        c.restore(&checkpoint).unwrap();
        edges = acknowledged;
        c.evaluate_wire(&r, &[0, 0], &[1, 1], &mut edges);
        let replay = c.evaluate_wire(&r, &[0, 0], &[2, 2], &mut edges)[0];
        assert_eq!(replay.drive, expected.drive);
        assert_eq!(replay.fire, expected.fire);
        let current = c.evaluate_wire(&r, &[0, 0], &[4, 4], &mut edges)[0];
        assert_eq!(
            current.drive, replay.drive,
            "two missed switch presses must preserve parity"
        );
        assert!(current.fire);
        assert!(!c.evaluate_wire(&r, &[0, 0], &[4, 4], &mut edges)[0].fire);
    }
}
