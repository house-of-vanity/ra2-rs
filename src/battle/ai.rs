//! Computer players use the same controller and actuator path as human players.
use super::{
    Phase, Session,
    ai_charge::Field,
    ai_controls,
    ai_engage::{Approach, Engage},
    ai_righting::Righting,
    ai_tactics,
};
use crate::{
    frontend::{Navigation, Page},
    gameplay::RobotBody,
};
use bevy::prelude::*;
use bevy_rapier3d::prelude::{Collider, Velocity};
use std::collections::BTreeMap;

/// From this difference in height on, the way to an enemy may lead over a ramp.
const LEVEL: f32 = 0.65;

pub(super) struct Brain {
    body: Entity,
    tactics: ai_tactics::Tactics,
    controls: ai_controls::AiControls,
    combat_sign: f32,
    obstacles: Vec<ai_tactics::Rect>,
    scan_timer: f32,
    waypoint: Option<Vec2>,
    height_waypoint: Option<Vec2>,
    height_timer: f32,
    height_target: Option<u32>,
    stuck: StuckPolicy,
    righting: Righting,
    engage: Option<Engage>,
}

#[derive(Default)]
struct StuckPolicy {
    target: Option<u32>,
    target_position: Vec2,
    best_distance: f32,
    recoveries: u8,
    recovering: bool,
    wait: f32,
}
impl StuckPolicy {
    fn update(
        &mut self,
        target: Option<(u32, Vec2)>,
        position: Vec2,
        recovering: bool,
        dt: f32,
    ) -> bool {
        let Some((id, target_position)) = target else {
            *self = Self::default();
            return false;
        };
        let distance = position.distance(target_position);
        if self.target != Some(id) || self.target_position.distance(target_position) > 1.5 {
            *self = Self {
                target: Some(id),
                target_position,
                best_distance: distance,
                ..Default::default()
            };
        }
        if distance + 0.75 < self.best_distance {
            self.best_distance = distance;
            self.recoveries = 0;
        }
        if recovering && !self.recovering && self.wait <= 0.0 {
            self.recoveries = self.recoveries.saturating_add(1);
            if self.recoveries >= 3 {
                self.wait = 10.0;
            }
        }
        self.recovering = recovering;
        if self.wait > 0.0 {
            self.wait = (self.wait - dt).max(0.0);
            return true;
        }
        false
    }
}

pub(crate) fn update(
    mut session: ResMut<Session>,
    nav: Res<Navigation>,
    net: Res<crate::multiplayer::Multiplayer>,
    catalog: Res<crate::editor::catalog::Catalog>,
    poses: Query<&Transform, With<RobotBody>>,
    solids: Query<(&Transform, &Collider), With<RobotBody>>,
    velocities: Query<&Velocity, With<RobotBody>>,
    arena_poses: Query<&Transform, Without<RobotBody>>,
    mut brains: Local<BTreeMap<u32, Brain>>,
    mut facing_cache: Local<BTreeMap<Entity, f32>>,
) {
    if (session.network && (!session.authority || session.net_waiting || session.net_paused))
        || nav.page != Page::Match
        || session.phase != Phase::Playing
    {
        if session.robots.is_empty() || session.phase == Phase::Setup {
            brains.clear();
            facing_cache.clear();
        }
        return;
    }
    let mode = session.mode;
    let robots: Vec<_> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let body = *robot.bodies.first()?;
            let pose = poses.get(body).ok()?;
            let sign = *facing_cache.entry(body).or_insert_with(|| {
                robot
                    .document
                    .as_ref()
                    .map_or(1.0, |document| combat_sign(document, &catalog))
            });
            let forward = pose.rotation * Vec3::NEG_Z * sign;
            let health = robot
                .damage
                .health
                .parts
                .first()
                .map_or(0.0, |part| part.fraction());
            Some(ai_tactics::Robot {
                id: robot.id,
                side: mode.side(robot.id as usize - 1),
                position: [pose.translation.x, pose.translation.z],
                forward: [forward.x, forward.z],
                health,
                alive: robot.running,
            })
        })
        .collect();
    let bounds = session
        .arena_state
        .bounds
        .map(|(min, max)| ai_tactics::Rect {
            min: [min.x, min.z],
            max: [max.x, max.z],
        });
    let positions: BTreeMap<u32, Vec3> = session
        .robots
        .iter()
        .filter_map(|robot| {
            poses
                .get(*robot.bodies.first()?)
                .ok()
                .map(|pose| (robot.id, pose.translation))
        })
        .collect();
    let objective = if mode == arena_core::match_rules::Mode::KingOfHill {
        session
            .arena_state
            .king
            .as_ref()
            .map(|zone| ai_tactics::Rect {
                min: [zone.min.x, zone.min.z],
                max: [zone.max.x, zone.max.z],
            })
    } else {
        None
    };
    let hazards: Vec<_> = session
        .hazards_runtime
        .iter()
        .flat_map(|trap| {
            trap.zones.iter().map(|zone| ai_tactics::Hazard {
                area: ai_tactics::Rect {
                    min: [zone.min.x, zone.min.z],
                    max: [zone.max.x, zone.max.z],
                },
                dangerous: true,
            })
        })
        .collect();
    let traps: Vec<_> = session
        .hazards_runtime
        .iter()
        .map(|trap| trap.spec.location)
        .collect();
    let danger: Vec<_> = hazards.iter().map(|hazard| hazard.area).collect();
    let look = brains.values().any(|brain| {
        brain.righting.clock.tick().is_some() && brain.engage.as_ref().is_some_and(Engage::looks)
    });
    let running: Vec<_> = session
        .robots
        .iter()
        .filter(|robot| look && robot.running && !robot.bodies.is_empty())
        .map(|robot| (robot.id, robot.bodies.clone()))
        .collect();
    let session = &mut *session;
    let geometry = &session.arena_state.ai_obstacles;
    let session_network = session.network;
    for robot in &mut session.robots {
        if (if session_network {
            !net.computer_slot(robot.id as usize - 1)
        } else {
            robot.id == 1
        }) || !robot.running
        {
            continue;
        }
        let Some(me) = robots.iter().find(|other| other.id == robot.id).copied() else {
            continue;
        };
        let (Some(document), Some(rig)) = (&robot.document, &robot.rig) else {
            continue;
        };
        let body = robot.bodies[0];
        if brains
            .get(&robot.id)
            .is_some_and(|brain| brain.body != body)
        {
            brains.remove(&robot.id);
        }
        let brain = brains.entry(robot.id).or_insert_with(|| {
            let bindings =
                std::fs::read_to_string(catalog.root.join("AI/Bindings.py")).unwrap_or_default();
            Brain {
                body,
                tactics: ai_tactics::Tactics::new(robot.id as u64),
                controls: ai_controls::AiControls::new(ai_controls::WiringAnalysis::new(
                    document, rig,
                )),
                combat_sign: combat_sign(document, &catalog),
                obstacles: Vec::new(),
                scan_timer: 0.0,
                waypoint: None,
                height_waypoint: None,
                height_timer: 0.0,
                height_target: None,
                stuck: StuckPolicy::default(),
                righting: Righting::new(&bindings, &document.name),
                engage: Engage::new(
                    &bindings,
                    document,
                    rig,
                    &catalog,
                    mode != arena_core::match_rules::Mode::TableTop,
                )
                .filter(|engage| {
                    use arena_core::match_rules::Mode::{KingOfHill, TableTop};
                    match mode {
                        // The scripts don't engage there. They `Reign`, which is still missing.
                        KingOfHill => false,
                        // `AvoidEdges` is missing too: no charging, and a car needs room to
                        // turn away.
                        TableTop => !engage.is_car() && engage.has_weapons(),
                        _ => true,
                    }
                }),
            }
        });
        brain.scan_timer -= crate::STEP as f32;
        let rescan = brain.scan_timer <= 0.0;
        if rescan {
            brain.scan_timer = 0.25;
            if let Ok(pose) = poses.get(body) {
                brain.obstacles = geometry.nearby(
                    pose.translation,
                    document.chassis.height.max(0.3),
                    8.0,
                    |entity| arena_poses.get(entity).ok().copied(),
                );
            }
        }
        let health = &robot.damage.health;
        let fired = brain.engage.as_mut().map_or(vec![], |engage| {
            engage.update(
                &mut brain.righting,
                health,
                &robot.bodies,
                &running,
                &solids,
            )
        });
        let engages = brain.engage.as_ref().is_some_and(Engage::drives);
        // It may stand still to aim, but not until it is counted out.
        let counting = session.immobility_countdown[robot.id as usize - 1] > 0;
        let aims = !counting && brain.engage.as_ref().is_some_and(|e| e.aiming);
        let decision = brain.tactics.decide(
            &ai_tactics::World {
                me,
                robots: &robots,
                bounds,
                objective,
                obstacles: &brain.obstacles,
                hazards: &hazards,
                radius: 0.6,
                engages,
                aims,
            },
            crate::STEP as f32,
        );
        let forward = Vec2::from_array(me.forward).normalize_or_zero();
        let mut direction = Vec2::from_array(decision.direction).normalize_or_zero();
        let location = Vec2::from_array(me.position);
        let self_position = positions.get(&robot.id).copied().unwrap_or(Vec3::ZERO);
        let target = decision.target.and_then(|id| positions.get(&id).copied());
        let waiting = brain.stuck.update(
            decision.target.zip(target.map(|p| Vec2::new(p.x, p.z))),
            location,
            decision.tactic == ai_tactics::Tactic::Recover,
            crate::STEP as f32,
        );
        if brain.height_target != decision.target {
            brain.height_target = None;
        }
        if target.is_some_and(|target| (target.y - self_position.y).abs() > LEVEL) {
            brain.height_target = decision.target;
        }
        let needs_height_route = brain.height_target.is_some()
            && target.is_some_and(|target| target.distance(self_position) > 2.5)
            && matches!(
                decision.tactic,
                ai_tactics::Tactic::Attack | ai_tactics::Tactic::Flank | ai_tactics::Tactic::Avoid
            );
        brain.height_timer -= crate::STEP as f32;
        if !needs_height_route {
            brain.height_waypoint = None;
            brain.height_timer = 0.0;
        } else if brain.height_timer <= 0.0 {
            brain.height_timer = 1.0;
            brain.height_waypoint =
                geometry.height_waypoint(self_position, target.unwrap(), |entity| {
                    arena_poses.get(entity).ok().copied()
                });
        }
        if rescan {
            brain.waypoint = if matches!(
                decision.tactic,
                ai_tactics::Tactic::Attack | ai_tactics::Tactic::Flank
            ) && !brain.obstacles.is_empty()
                && direction != Vec2::ZERO
            {
                let goal = target.filter(|_| engages);
                let goal = goal.map_or(5.0, |enemy| enemy.xz().distance(location).min(5.0));
                let destination = location + direction * goal;
                super::ai_obstacles::waypoint(location, destination, &brain.obstacles, 0.6)
                    .filter(|p| p.distance(destination) > 0.1)
            } else {
                None
            };
        }
        if !matches!(
            decision.tactic,
            ai_tactics::Tactic::Attack | ai_tactics::Tactic::Flank
        ) {
            brain.waypoint = None;
        }
        if let Some(waypoint) = brain.waypoint {
            let to_waypoint = waypoint - location;
            if to_waypoint.length() > 0.2 {
                direction = to_waypoint.normalize_or_zero();
            } else {
                brain.waypoint = None;
            }
        }
        let height_waypoint = brain.height_waypoint.filter(|waypoint| {
            super::ai_obstacles::line_clear(location, *waypoint, &brain.obstacles)
        });
        if let Some(waypoint) = height_waypoint {
            direction = (waypoint - location).normalize_or_zero();
        }
        let charged = brain.engage.as_ref().and_then(Engage::target);
        let approach = |(enemy, position): (u32, Vec3)| {
            let detour = match decision.tactic {
                ai_tactics::Tactic::Attack => false,
                ai_tactics::Tactic::Avoid => true,
                _ => return None,
            };
            let rotation = poses.get(body).ok()?.rotation;
            let side = brain.engage.as_ref()?.side;
            let (nose, front) = nose(rotation, side, brain.combat_sign);
            let front = front.unwrap_or(forward);
            let to = |point: Vec2| {
                let way = point - location;
                (front.angle_to(way), way.length())
            };
            let climbs = (position.y - self_position.y).abs() > LEVEL;
            let velocity = velocities.get(body).ok()?;
            let aim = to(position.xz());
            Some(Approach {
                enemy,
                aim,
                way: match height_waypoint.or(brain.waypoint) {
                    Some(point) => to(point),
                    None if detour => (front.angle_to(direction), aim.1),
                    None => aim,
                },
                // Charging goes straight at the enemy, unless that is on another level.
                detour: detour || charged.is_some() && height_waypoint.is_some() && climbs,
                speed: velocity.linear.dot(nose),
                turning: -velocity.angular.y,
                upside_down: (rotation * Vec3::Y).y < 0.,
                field: Field {
                    me: self_position,
                    enemy: position,
                    front,
                    trap: traps.iter().copied().min_by(|a, b| {
                        let gap = |trap: &Vec3| trap.xz().distance(position.xz());
                        gap(a).total_cmp(&gap(b))
                    }),
                    walls: &brain.obstacles,
                    traps: &danger,
                    bounds,
                },
            })
        };
        let chosen = decision.target.zip(target);
        // A charge stays with its enemy until the next thought.
        let kept = charged.filter(|id| Some(*id) != decision.target);
        let kept = kept.and_then(|id| approach((id, *positions.get(&id)?)));
        let chosen = chosen.filter(|_| engages && !waiting).and_then(approach);
        let engaged = brain
            .engage
            .as_mut()
            .and_then(|e| e.drive(chosen, kept, &mut brain.righting));
        let dot = forward.dot(direction).clamp(-1.0, 1.0);
        let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
        let reverse_allowed = matches!(
            decision.tactic,
            ai_tactics::Tactic::Recover | ai_tactics::Tactic::Flee
        );
        if !reverse_allowed && dot < -0.8 && turn.abs() < 0.25 {
            turn = if robot.id % 2 == 0 { 1.0 } else { -1.0 };
        }
        let intent = ai_controls::Intent {
            forward: if direction == Vec2::ZERO {
                0.0
            } else if dot < -0.5 && reverse_allowed {
                -0.5
            } else if dot < -0.5 {
                0.0
            } else {
                dot.max(0.25)
            } * brain.combat_sign
                * f32::from(!waiting),
            turn: if waiting { 0.0 } else { turn },
            fire: false,
        };
        let upside_down = poses
            .get(body)
            .is_ok_and(|p| (p.rotation * Vec3::Y).y < 0.0);
        let righting = brain.righting.update(upside_down);
        let presses = brain.righting.fires();
        if presses {
            // The scripts press the trigger whether or not the weapon has reloaded.
            brain.controls.skip_reload();
        }
        let engaged = engaged.filter(|_| righting.is_none());
        let intent = match (righting, engaged) {
            (Some(intent), _) => intent,
            (None, Some(_)) => ai_controls::Intent::default(),
            (None, None) => intent,
        };
        let resources = (rig.electrical.capacity <= 0.0 || rig.electrical.fraction() > 0.08)
            && (rig.pneumatic.capacity <= 0.0 || rig.pneumatic.fraction() > 0.08);
        let (fire, spin_up) = if brain.engage.is_some() {
            (false, false)
        } else {
            weapon_intent(
                self_position,
                target,
                forward,
                &brain.obstacles,
                resources && !waiting && decision.tactic != ai_tactics::Tactic::Recover,
            )
        };
        let mut samples = brain.controls.samples_with_spin(
            ai_controls::Intent {
                fire: fire || presses,
                ..intent
            },
            spin_up,
        );
        if let Some(engage) = &brain.engage {
            engage.press(&mut samples, &fired, engaged);
        }
        let mut commands = robot.controls.evaluate(document, &samples);
        for (command, old) in commands.iter_mut().zip(&robot.commands) {
            command.fire |= old.fire;
        }
        robot.commands = commands;
    }
}

/// Where the front of a robot points, in space and on the floor (4df320). `side` is for one that
/// is built sideways: on its back that front is on the other side. `None` if it stands on end.
fn nose(rotation: Quat, side: f32, sign: f32) -> (Vec3, Option<Vec2>) {
    let nose = rotation * Quat::from_rotation_y(-side) * Vec3::NEG_Z * sign;
    (nose, nose.xz().try_normalize())
}

fn weapon_intent(
    position: Vec3,
    target: Option<Vec3>,
    forward: Vec2,
    obstacles: &[ai_tactics::Rect],
    resources: bool,
) -> (bool, bool) {
    let Some(target) = target.filter(|target| target.is_finite()) else {
        return (false, false);
    };
    if !position.is_finite() || !resources || (target.y - position.y).abs() > 1.0 {
        return (false, false);
    }
    let from = Vec2::new(position.x, position.z);
    let to = Vec2::new(target.x, target.z);
    let delta = to - from;
    let distance = delta.length();
    if !super::ai_obstacles::line_clear(from, to, obstacles) {
        return (false, false);
    }
    let facing = forward.normalize_or_zero().dot(delta.normalize_or_zero());
    (distance <= 2.5 && facing >= 0.35, distance <= 6.0)
}

/// Native bindings explicitly specify the combat-facing side for stock robots.
/// For custom designs, infer front/back only from a clearly offset weapon; a
/// central or sideways weapon leaves the editor's forward direction unchanged.
fn combat_sign(
    robot: &arena_core::robot::RobotDefinition,
    catalog: &crate::editor::catalog::Catalog,
) -> f32 {
    if let Ok(bindings) = std::fs::read_to_string(catalog.root.join("AI/Bindings.py"))
        && let Some(sign) = native_combat_sign(&bindings, &robot.name)
    {
        return sign;
    }
    let Ok(frozen) = catalog.freeze(robot) else {
        return 1.0;
    };
    let mut sum = 0.0;
    let mut count = 0;
    for (index, component) in robot.components.iter().enumerate() {
        if !component.class.eq_ignore_ascii_case("weapon") {
            continue;
        }
        if let Some(part) = frozen
            .assembly
            .parts
            .iter()
            .find(|part| part.component == index)
        {
            sum += part.transform.w_axis.z;
            count += 1;
        }
    }
    if count > 0 && sum / count as f32 > 0.12 {
        -1.0
    } else {
        1.0
    }
}

fn native_combat_sign(bindings: &str, robot_name: &str) -> Option<f32> {
    for line in bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
    {
        let Some((_, tail)) = line.split_once('"') else {
            continue;
        };
        let Some((name, rest)) = tail.split_once('"') else {
            continue;
        };
        if !name.eq_ignore_ascii_case(robot_name) {
            continue;
        }
        if let Some((_, nose)) = rest.split_once("'nose'")
            && let Some((_, value)) = nose.split_once(':')
        {
            let value = value
                .split([',', '}'])
                .next()
                .unwrap_or("")
                .trim()
                .replace(' ', "");
            if value == "math.pi" || value == "-math.pi" {
                return Some(-1.0);
            }
            if value == "0" || value == "0.0" {
                return Some(1.0);
            }
            // Side-facing or other angles cannot be represented by reversing
            // throttle; retain ordinary drive orientation instead.
            return Some(1.0);
        }
        return Some(1.0);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{StuckPolicy, native_combat_sign, nose, weapon_intent};
    use crate::battle::ai_tactics::Rect;
    use bevy::prelude::{Quat, Vec2, Vec3};
    use std::f32::consts::{FRAC_PI_2, PI};
    #[test]
    fn a_sideways_nose_changes_sides_when_the_robot_rolls_over() {
        let front = |rotation, side| nose(rotation, side, 1.).1.map(|front| front.round());
        for (side, upright, rolled) in [
            (0., Vec2::NEG_Y, Vec2::NEG_Y),
            (FRAC_PI_2, Vec2::X, Vec2::NEG_X),
        ] {
            assert_eq!(front(Quat::IDENTITY, side), Some(upright));
            assert_eq!(front(Quat::from_rotation_z(PI), side), Some(rolled));
        }
        // Halfway it points straight up or down.
        let up = nose(Quat::from_xyzw(-0.5, -0.5, -0.5, 0.5), 0., 1.);
        assert_eq!((up.0.y.abs(), up.1), (1., None));
    }
    #[test]
    fn repeated_failed_recoveries_conserve_resources_until_target_moves() {
        let mut state = StuckPolicy::default();
        let target = Some((1, Vec2::new(5.0, 0.0)));
        for _ in 0..2 {
            assert!(!state.update(target, Vec2::ZERO, true, 0.1));
            assert!(!state.update(target, Vec2::ZERO, false, 0.1));
        }
        assert!(state.update(target, Vec2::ZERO, true, 0.1));
        assert!(state.update(target, Vec2::ZERO, false, 0.1));
        assert!(!state.update(Some((1, Vec2::new(7.0, 0.0))), Vec2::ZERO, false, 0.1));
    }

    #[test]
    fn weapon_use_depends_on_distance_facing_obstacles_and_resources() {
        let at = Vec3::ZERO;
        let forward = Vec2::NEG_Y;
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -12.)), forward, &[], true),
            (false, false)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -4.)), forward, &[], true),
            (false, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[], true),
            (true, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., 1.)), forward, &[], true),
            (false, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 2., -1.)), forward, &[], true),
            (false, false)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[], false),
            (false, false)
        );
        let wall = Rect {
            min: [-1., -0.6],
            max: [1., -0.4],
        };
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[wall], true),
            (false, false)
        );
    }
    #[test]
    fn reads_original_combat_facing_without_running_python() {
        let bindings = "# list.append( (\"Dummy\", \"Rammer\", {'nose': math.pi}) )\nlist.append( (\"BackSlash\", \"Flipper\", { 'nose' : math.pi, 'weapons': (16, 17) }) )\nlist.append( (\"Scout\", \"Flipper\", {}) )";
        assert_eq!(native_combat_sign(bindings, "backslash"), Some(-1.0));
        assert_eq!(native_combat_sign(bindings, "Scout"), Some(1.0));
        assert_eq!(native_combat_sign(bindings, "Dummy"), None);
    }
}
