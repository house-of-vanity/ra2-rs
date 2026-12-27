mod floors;

use super::while_on;
use crate::{
    battle::{
        Session,
        ai::{self, Course},
        ai_tactics::{Rect, Tactic},
        arena::Zone,
    },
    gameplay::{RobotBody, RobotInstance, tyres::Tyres},
};
use arena_core::mechanism::ActuatorKind;
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use floors::Floors;
use std::{collections::BTreeMap, f32::consts::FRAC_PI_2};

pub(super) const ID: &str = "smart-driving";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        while_on(ID, steer.after(ai::plan).before(ai::act)),
    );
}

const REACTION: f32 = 0.4;
const AHEAD: f32 = 0.8;
const OUTLOOK: f32 = 2.2;
const BRINK: f32 = 0.3;
const SINGED: f32 = 0.6;
const ENDURANCE: f32 = 3.0;
const PATIENCE: f32 = 1.5;

#[derive(Default)]
struct Ground {
    age: f32,
    parts: Vec<(Entity, Transform)>,
    floors: Option<Floors>,
}
impl Ground {
    fn look(
        &mut self,
        session: &Session,
        arena: impl Fn(Entity) -> Option<Transform>,
    ) -> Option<&Floors> {
        let meshes = session.arena_state.ai_obstacles.meshes();
        self.age -= crate::STEP as f32;
        let same = |parts: &[(Entity, Transform)]| {
            parts.len() == meshes.len() && parts.iter().zip(meshes).all(|(a, b)| a.0 == b.0)
        };
        if self.age <= 0.0 || !same(&self.parts) {
            self.age = 1.0;
            let parts: Vec<_> = meshes
                .iter()
                .map(|(part, _)| (*part, arena(*part).unwrap_or_default()))
                .collect();
            let still = same(&self.parts)
                && parts.iter().zip(&self.parts).all(|((_, now), (_, then))| {
                    now.translation.distance(then.translation) < 0.05
                        && now.rotation.angle_between(then.rotation) < 0.01
                });
            if !still {
                let triangles: Vec<_> = meshes
                    .iter()
                    .filter_map(|(part, triangles)| Some((arena(*part)?, triangles)))
                    .flat_map(|(at, triangles)| {
                        let world = move |t: &[Vec3; 3]| t.map(|v| at.transform_point(v));
                        triangles.iter().map(world)
                    })
                    .collect();
                self.floors = Floors::new(&triangles);
                self.parts = parts;
            }
        }
        self.floors.as_ref()
    }
}

enum Descent {
    StopShort,
    SlowDown,
    Follow,
}

struct Memory {
    body: Entity,
    radius: f32,
    front_axle: f32,
    low_arm: bool,
    last_rise: Option<Vec2>,
    looks_in: f32,
    detour: Option<Vec2>,
    heat: f32,
    stalled: f32,
    freeing: f32,
    stuck_at: Vec2,
    backs: bool,
}

fn steer(
    mut session: ResMut<Session>,
    poses: Query<(&Transform, Option<&Velocity>), With<RobotBody>>,
    tyres: Query<(&Transform, &Tyres)>,
    arena: Query<&Transform, Without<RobotBody>>,
    mut ground: Local<Ground>,
    mut memories: Local<BTreeMap<u32, Memory>>,
    settings: Res<crate::settings::EngineSettings>,
) {
    if settings.is_changed() {
        memories.clear();
    }
    if session.drivers.courses.is_empty()
        || session
            .arenas
            .get(session.arena)
            .is_none_or(|arena| arena.key != "bridge")
    {
        return;
    }
    let session = &mut *session;
    let part = |part: Entity| arena.get(part).ok().copied();
    let Some(floors) = ground.look(session, part) else {
        return;
    };
    let zones = session.hazards_runtime.iter().flat_map(|trap| &trap.zones);
    let traps: Vec<Rect> = zones.map(area).collect();
    let chassis = |id| {
        let robot = session.robots.iter().find(|r| r.id == id)?;
        let body = *robot.bodies.first()?;
        let (pose, velocity) = poses.get(body).ok()?;
        Some((robot, body, pose, velocity.copied().unwrap_or_default()))
    };
    let side = |id: u32| session.mode.side(id as usize - 1);
    for course in &mut session.drivers.courses {
        let Some((robot, body, pose, motion)) = chassis(course.robot) else {
            continue;
        };
        if pose.up().y < 0.0 {
            continue;
        }
        let at = pose.translation;
        let known = memories.get(&robot.id).is_some_and(|m| m.body == body);
        if !known {
            let nose = pose.rotation.inverse() * Vec3::new(course.forward.x, 0., course.forward.y);
            let (radius, low_arm) = reach(robot, &poses, nose);
            memories.insert(
                robot.id,
                Memory {
                    body,
                    radius: radius.clamp(0.8, 1.8),
                    front_axle: front_axle(robot, nose),
                    low_arm,
                    last_rise: None,
                    looks_in: 0.0,
                    detour: None,
                    heat: 0.0,
                    stalled: 0.0,
                    freeing: 0.0,
                    stuck_at: Vec2::ZERO,
                    backs: false,
                },
            );
        }
        let Some(memory) = memories.get_mut(&robot.id) else {
            continue;
        };
        let chasing = matches!(
            course.tactic,
            Tactic::Attack | Tactic::Flank | Tactic::Avoid
        );
        let goal = course.target.filter(|_| chasing).and_then(|id| {
            let (rival, _, pose, motion) = chassis(id)?;
            let target = pose.translation;
            let another = session
                .robots
                .iter()
                .any(|r| r.running && r.id != rival.id && side(r.id) != side(robot.id));
            let descent = if another && traps.iter().any(|&t| inside(t, target.xz(), SINGED)) {
                Descent::StopShort
            } else if motion.linear.xz().dot(target.xz() - at.xz()) > 0. {
                Descent::Follow
            } else {
                Descent::SlowDown
            };
            Some((target, descent))
        });
        let counting_out = session.immobility_countdown[robot.id as usize - 1] > 0;
        let wheels = tyres
            .iter_many(&robot.bodies)
            .flatten()
            .flat_map(|(pose, treads)| {
                treads
                    .0
                    .iter()
                    .filter(|t| robot.damage.health.operational(t.component))
                    .map(move |t| pose.transform_point(t.center))
            });
        memory.steer(
            course,
            floors,
            &traps,
            at,
            goal,
            motion,
            wheels,
            counting_out,
        );
    }
}

impl Memory {
    #[allow(clippy::too_many_arguments)]
    fn steer(
        &mut self,
        course: &mut Course,
        floors: &Floors,
        traps: &[Rect],
        at: Vec3,
        target: Option<(Vec3, Descent)>,
        motion: Velocity,
        wheels: impl IntoIterator<Item = Vec3>,
        counting_out: bool,
    ) {
        let (goal, descent) = target.unzip();
        let velocity = motion.linear.xz();
        let (step, location, radius) = (crate::STEP as f32, at.xz(), self.radius);
        let trapped = traps.iter().any(|&trap| inside(trap, location, SINGED));
        self.heat = if trapped { self.heat + step } else { 0.0 };
        let leaves = self.heat > ENDURANCE;
        let forward = course.forward;
        let pivot = if leaves {
            at
        } else {
            at + Vec3::new(forward.x, 0., forward.y) * self.front_axle
        };
        self.looks_in -= step;
        if self.looks_in <= 0.0 {
            self.looks_in = 0.25;
            self.detour = if leaves {
                floors.refuge(at, radius, traps)
            } else {
                goal.and_then(|goal| floors.detour(pivot, goal, radius, traps))
            };
        }
        let detour = self
            .detour
            .filter(|_| course.tactic != Tactic::Recover && (leaves || goal.is_some()));
        let steps_down = !leaves
            && detour.is_none()
            && goal.is_some_and(|goal| floors.steps_down(at, goal.xz()));
        let (margin, brake_margin) = match descent.filter(|_| steps_down) {
            Some(Descent::Follow) => (0., 0.),
            Some(Descent::SlowDown) => (0., BRINK),
            Some(Descent::StopShort) | None => (BRINK, BRINK),
        };
        let falls = |by: Vec2| !floors.carries(at, location + by, margin);
        let (way, to_go) = if let Some(next) = detour {
            (next - pivot.xz()).normalize_and_length()
        } else {
            let to = goal.map(|goal| goal.xz());
            let tight = to.is_some_and(|to| !floors.carries(at, to, radius));
            let (way, to_go) = to.map_or((course.direction, OUTLOOK), |to| {
                (to - location).normalize_and_length()
            });
            let clear = if tight {
                (to_go - radius).max(0.0)
            } else {
                to_go
            };
            let way = if steps_down && tight {
                way
            } else {
                floors.clear_way(at, way, clear.min(OUTLOOK), radius)
            };
            (way, to_go)
        };
        let fights = goal.is_some_and(|goal| goal.distance(at) < 2.6);
        if self.low_arm && self.front_axle == 0. && !course.steers {
            if fights || goal.is_none() {
                self.last_rise = None;
            } else if floors.climbs(at, location + way * to_go.min(radius + OUTLOOK)) {
                self.last_rise = Some(location);
            } else if self
                .last_rise
                .is_some_and(|p| p.distance(location) > 2. * radius)
            {
                self.last_rise = None;
            }
        }
        let wheels_first = self.last_rise.is_some();
        let forward = if wheels_first { -forward } else { forward };
        let backs_off = matches!(course.tactic, Tactic::Recover | Tactic::Flee);
        let sliding =
            self.front_axle > 0.0 && !backs_off && velocity.perp_dot(way).abs() > velocity.dot(way);
        let (mut throttle, mut turn) = if way == Vec2::ZERO {
            (0.0, 0.0)
        } else if course.steers && !backs_off {
            let heading = forward.angle_to(way).abs();
            self.backs = if self.backs {
                heading > 0.3 && !falls(-forward * AHEAD)
            } else {
                heading > FRAC_PI_2 || falls(forward * AHEAD)
            };
            let pace = if self.backs { -2.0 } else { 2.0 };
            follow(forward, way, to_go, velocity, pace, 0.0)
        } else if detour.is_some() || sliding {
            let yaw = if detour.is_some() && !course.steers {
                motion.angular.y
            } else {
                0.0
            };
            follow(forward, way, to_go, velocity, 0.4, yaw)
        } else {
            head(forward, way, backs_off, course.robot)
        };
        let stands = velocity.length() < 0.1 && throttle.abs().max(turn.abs()) > 0.2;
        self.stalled = if stands && !fights {
            self.stalled + step
        } else {
            0.0
        };
        if self.freeing == 0.0 {
            self.stuck_at = location;
        }
        let stuck = counting_out || self.stalled > PATIENCE;
        let freeing = self.freeing > 0.0 && self.freeing < 4.0;
        self.freeing = if (stuck || freeing)
            && location.distance(self.stuck_at) < 1.0
            && course.tactic != Tactic::Idle
        {
            self.freeing + step
        } else {
            0.0
        };
        let travel = velocity * REACTION;
        let ahead = forward * AHEAD;
        let rolling = velocity.length() > 0.3;
        let mut brake = rolling && !floors.carries(at, location + travel, brake_margin);
        let mut front_drop = false;
        let mut rear_drop = false;
        for wheel in wheels {
            let wheel = wheel.xz();
            let supported = |point| floors.carries(at, point, 0.0);
            if !floors.carries(at, wheel, BRINK) {
                front_drop |= !supported(wheel + ahead);
                rear_drop |= !supported(wheel - ahead);
            }
            brake |= rolling && !supported(wheel + travel) && supported(wheel);
        }
        let away = if front_drop { -1.0 } else { 1.0 };
        if front_drop != rear_drop && !falls(ahead * away) {
            throttle = away;
            turn = 0.0;
        } else if brake {
            throttle = -velocity.normalize().dot(forward);
            turn *= 1.0 - throttle.abs();
        } else if floors.brink(at, margin) && falls(ahead) != falls(-ahead) {
            throttle = if falls(ahead) { -1.0 } else { 1.0 };
            turn = 0.0;
        } else if self.freeing > 0.0 {
            let power = (0.5 + 0.4 * (self.freeing % 2.0)).min(1.0);
            let first = if ((self.freeing / 2.0) as u32).is_multiple_of(2) {
                -1.0
            } else {
                1.0
            };
            let rolls = velocity.dot(forward) * first > 0.2;
            let side = if rolls && falls(forward * first * AHEAD) {
                -first
            } else {
                first
            };
            throttle = side * power;
            turn = [0.0, 1.0, -1.0][(self.freeing / 4.0) as usize % 3];
        } else if throttle != 0.0 && falls(forward * throttle.signum() * AHEAD) {
            let back = -throttle.signum();
            throttle = if !falls(forward * back * AHEAD) {
                back * 0.5
            } else if turn.abs() < 0.3 {
                -back * 0.25
            } else {
                0.0
            };
            if course.steers {
                turn = -turn;
            }
        }
        if wheels_first {
            throttle = -throttle;
        }
        let active = !(course.waiting && fights) || trapped || self.freeing > 0.0;
        (course.throttle, course.turn) = if active { (throttle, turn) } else { (0.0, 0.0) };
    }
}

fn head(forward: Vec2, direction: Vec2, backs_off: bool, robot: u32) -> (f32, f32) {
    let ahead = forward.dot(direction).clamp(-1.0, 1.0);
    let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
    if !backs_off && ahead < -0.8 && turn.abs() < 0.25 {
        turn = if robot.is_multiple_of(2) { 1.0 } else { -1.0 };
    }
    let throttle = if ahead < -0.5 {
        if backs_off { -0.5 } else { 0.0 }
    } else {
        ahead.max(0.25)
    };
    (throttle, turn)
}

fn follow(
    forward: Vec2,
    way: Vec2,
    to_go: f32,
    velocity: Vec2,
    slowest: f32,
    yaw: f32,
) -> (f32, f32) {
    let heading = -forward.angle_to(way);
    let rotation = yaw * REACTION;
    let overshoots = rotation.signum() == heading.signum() && rotation.abs() > heading.abs();
    let aim = if overshoots {
        heading - rotation
    } else {
        heading
    };
    let turn = (aim * 2.0).clamp(-1.0, 1.0);
    let pace = if slowest < 0.0 {
        slowest
    } else {
        let fastest = (2.0 + 0.6 * to_go).min(6.0);
        (fastest * (1.0 - 2.0 * heading.abs())).max(slowest)
    };
    let throttle = (pace - velocity.dot(forward)) * 2.0;
    (throttle.clamp(-1.0, 1.0), turn * slowest.signum())
}

fn front_axle(robot: &RobotInstance, nose: Vec3) -> f32 {
    let Some(rig) = &robot.rig else {
        return 0.;
    };
    let mut total = 0.;
    let mut count = 0;
    for joint in &rig.joints {
        if joint.parent == 0
            && joint.kind == ActuatorKind::Passive
            && !robot.damage.bodies[joint.child].wheels.is_empty()
        {
            total += joint.anchor.dot(nose);
            count += 1;
        }
    }
    (total / count.max(1) as f32).max(0.)
}

fn reach(
    robot: &RobotInstance,
    poses: &Query<(&Transform, Option<&Velocity>), With<RobotBody>>,
    nose: Vec3,
) -> (f32, bool) {
    let pose = |body: &Entity| poses.get(*body).ok().map(|(pose, _)| pose.to_matrix());
    let Some(chassis) = robot.bodies.first().and_then(pose) else {
        return (0.0, false);
    };
    let parts = robot.bodies.iter().zip(&robot.damage.bodies);
    let corners = parts.enumerate().flat_map(|(i, (body, parts))| {
        let arm = robot.rig.iter().flat_map(|rig| &rig.joints).any(|joint| {
            joint.child == i
                && matches!(
                    joint.kind,
                    ActuatorKind::Burst
                        | ActuatorKind::BurstPiston
                        | ActuatorKind::Piston
                        | ActuatorKind::Servo
                )
        });
        let body = pose(body).map(|body| chassis.inverse() * body);
        parts.solids.iter().flat_map(move |solid| {
            let shape = Mat4::from_rotation_translation(solid.rotation, solid.position);
            let corners = solid.collider.raw.compute_local_aabb().vertices();
            corners
                .into_iter()
                .filter_map(move |corner| Some(((body? * shape).transform_point3(corner), arm)))
        })
    });
    let mut radius = 0.0_f32;
    let mut low_arm = false;
    for (corner, arm) in corners {
        radius = radius.max(corner.xz().abs().max_element());
        low_arm |= arm && corner.y < -0.02 && corner.dot(nose) > 0.;
    }
    (radius, low_arm)
}

fn area(zone: &Zone) -> Rect {
    Rect {
        min: zone.min.xz().to_array(),
        max: zone.max.xz().to_array(),
    }
}

fn inside(area: Rect, point: Vec2, margin: f32) -> bool {
    point.cmpge(Vec2::from(area.min) - margin).all()
        && point.cmple(Vec2::from(area.max) + margin).all()
}

#[cfg(test)]
mod tests;
