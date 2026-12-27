//! Computer players use the same controller and actuator path as human players.
use super::{Phase, Session, ai_controls, ai_route, ai_tactics};
use crate::{
    frontend::{Navigation, Page},
    gameplay::RobotBody,
};
use arena_core::route::Handling;
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use std::collections::BTreeMap;

pub(super) struct Brain {
    body: Entity,
    tactics: ai_tactics::Tactics,
    controls: ai_controls::AiControls,
    combat_sign: f32,
    route: ai_route::Follower,
    obstacles: Vec<ai_tactics::Rect>,
    scan_timer: f32,
    waypoint: Option<Vec2>,
    height_waypoint: Option<Vec2>,
    height_timer: f32,
    height_target: Option<u32>,
    stuck: StuckPolicy,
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
    poses: Query<(&Transform, Option<&Velocity>), With<RobotBody>>,
    arena_poses: Query<&Transform, Without<RobotBody>>,
    mut brains: Local<BTreeMap<u32, Brain>>,
    mut profiles: Local<BTreeMap<Entity, (f32, Handling)>>,
) {
    if (session.network && (!session.authority || session.net_waiting || session.net_paused))
        || nav.page != Page::Match
        || session.phase != Phase::Playing
    {
        if session.robots.is_empty() || session.phase == Phase::Setup {
            brains.clear();
            profiles.clear();
        }
        return;
    }
    let mode = session.mode;
    let robots: Vec<_> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let body = *robot.bodies.first()?;
            let (pose, _) = poses.get(body).ok()?;
            let (sign, _) = *profiles.entry(body).or_insert_with(|| {
                let Some(document) = &robot.document else {
                    return (1.0, Handling::default());
                };
                let bindings = std::fs::read_to_string(catalog.root.join("AI/Bindings.py"))
                    .unwrap_or_default();
                let sign = native_combat_sign(&bindings, &document.name)
                    .unwrap_or_else(|| combat_sign(document, &catalog));
                (sign, native_handling(&bindings, &document.name))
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
    let positions: BTreeMap<u32, (Vec3, f32)> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let (pose, _) = poses.get(*robot.bodies.first()?).ok()?;
            // OnBridge tests the middle of the chassis, not the floor under it.
            let height = robot.document.as_ref().map_or(0., |doc| doc.chassis.height);
            Some((
                robot.id,
                (pose.translation, pose.translation.y + height * 0.5),
            ))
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
    let session = &mut *session;
    let geometry = &session.arena_state.ai_obstacles;
    let routes = session.arena_state.routes.as_ref();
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
        let brain = brains.entry(robot.id).or_insert_with(|| Brain {
            body,
            tactics: ai_tactics::Tactics::new(robot.id as u64),
            controls: ai_controls::AiControls::new(ai_controls::WiringAnalysis::new(document, rig)),
            combat_sign: profiles[&body].0,
            route: ai_route::Follower::new(profiles[&body].1),
            obstacles: Vec::new(),
            scan_timer: 0.0,
            waypoint: None,
            height_waypoint: None,
            height_timer: 0.0,
            height_target: None,
            stuck: StuckPolicy::default(),
        });
        brain.scan_timer -= crate::STEP as f32;
        let rescan = brain.scan_timer <= 0.0;
        if rescan {
            brain.scan_timer = 0.25;
            if let Ok((pose, _)) = poses.get(body) {
                brain.obstacles = geometry.nearby(
                    pose.translation,
                    document.chassis.height.max(0.3),
                    8.0,
                    |entity| arena_poses.get(entity).ok().copied(),
                );
            }
        }
        let decision = brain.tactics.decide(
            &ai_tactics::World {
                me,
                robots: &robots,
                bounds,
                objective,
                obstacles: &brain.obstacles,
                hazards: &hazards,
                has_routes: routes.is_some(),
                radius: 0.6,
            },
            crate::STEP as f32,
        );
        let forward = Vec2::from_array(me.forward).normalize_or_zero();
        let mut direction = Vec2::from_array(decision.direction).normalize_or_zero();
        let location = Vec2::from_array(me.position);
        let (self_position, middle) = positions[&robot.id];
        let opponent = decision.target.and_then(|id| positions.get(&id));
        let target = opponent.map(|&(position, _)| position);
        let waiting = brain.stuck.update(
            decision.target.zip(target.map(|p| Vec2::new(p.x, p.z))),
            location,
            decision.tactic == ai_tactics::Tactic::Recover,
            crate::STEP as f32,
        );
        if brain.height_target != decision.target {
            brain.height_target = None;
        }
        if target.is_some_and(|target| (target.y - self_position.y).abs() > 0.65) {
            brain.height_target = decision.target;
        }
        let needs_height_route = routes.is_none()
            && brain.height_target.is_some()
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
        if rescan && routes.is_none() {
            brain.waypoint = if matches!(
                decision.tactic,
                ai_tactics::Tactic::Attack | ai_tactics::Tactic::Flank
            ) && !brain.obstacles.is_empty()
                && direction != Vec2::ZERO
            {
                let destination = location + direction * 5.0;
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
        if let Some(waypoint) = brain.height_waypoint
            && super::ai_obstacles::line_clear(location, waypoint, &brain.obstacles)
        {
            direction = (waypoint - location).normalize_or_zero();
        }
        let dot = forward.dot(direction).clamp(-1.0, 1.0);
        let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
        let reverse_allowed = matches!(
            decision.tactic,
            ai_tactics::Tactic::Recover | ai_tactics::Tactic::Flee
        );
        if !reverse_allowed && dot < -0.8 && turn.abs() < 0.25 {
            turn = if robot.id % 2 == 0 { 1.0 } else { -1.0 };
        }
        let routed = routes.and_then(|routes| {
            let destination = decision
                .destination
                .map(|[x, z]| Vec3::new(x, opponent.map_or(middle, |&(_, y)| y), z));
            let velocity = poses.get(body).ok()?.1.copied().unwrap_or_default();
            brain.route.drive(
                routes,
                mode == arena_core::match_rules::Mode::TableTop,
                self_position.with_y(middle),
                destination,
                forward,
                velocity,
            )
        });
        let mut intent = routed.unwrap_or(ai_controls::Intent {
            forward: if direction == Vec2::ZERO {
                0.0
            } else if dot < -0.5 && reverse_allowed {
                -0.5
            } else if dot < -0.5 {
                0.0
            } else {
                dot.max(0.25)
            },
            turn,
            fire: false,
        });
        intent.forward *= brain.combat_sign;
        if waiting {
            intent = ai_controls::Intent::default();
        }
        let resources = (rig.electrical.capacity <= 0.0 || rig.electrical.fraction() > 0.08)
            && (rig.pneumatic.capacity <= 0.0 || rig.pneumatic.fraction() > 0.08);
        let (fire, spin_up) = weapon_intent(
            self_position,
            target,
            forward,
            &brain.obstacles,
            resources && !waiting && decision.tactic != ai_tactics::Tactic::Recover,
        );
        let samples = brain
            .controls
            .samples_with_spin(ai_controls::Intent { fire, ..intent }, spin_up);
        let mut commands = robot.controls.evaluate(document, &samples);
        for (command, old) in commands.iter_mut().zip(&robot.commands) {
            command.fire |= old.fire;
        }
        robot.commands = commands;
    }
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

/// For custom designs, infer front/back only from a clearly offset weapon; a
/// central or sideways weapon leaves the editor's forward direction unchanged.
fn combat_sign(
    robot: &arena_core::robot::RobotDefinition,
    catalog: &crate::editor::catalog::Catalog,
) -> f32 {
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

fn binding<'a>(bindings: &'a str, robot_name: &str) -> Option<&'a str> {
    bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
        .find_map(|line| {
            let (name, rest) = line.split_once('"')?.1.split_once('"')?;
            name.eq_ignore_ascii_case(robot_name).then_some(rest)
        })
}

fn setting<'a>(binding: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = binding.split_once(&format!("'{name}'"))?;
    rest.split_once(':')?
        .1
        .split([',', '}'])
        .next()
        .map(str::trim)
}

fn native_combat_sign(bindings: &str, robot_name: &str) -> Option<f32> {
    let nose = setting(binding(bindings, robot_name)?, "nose")
        .unwrap_or_default()
        .replace(' ', "");
    // Side-facing angles cannot be represented by reversing throttle.
    Some(if matches!(nose.as_str(), "math.pi" | "-math.pi") {
        -1.
    } else {
        1.
    })
}

fn native_handling(bindings: &str, robot_name: &str) -> Handling {
    let binding = binding(bindings, robot_name).unwrap_or_default();
    let number = |name, default| {
        setting(binding, name)
            .and_then(|value| value.parse().ok())
            .filter(|value: &f32| value.is_finite() && *value > 0.0)
            .unwrap_or(default)
    };
    let usual = Handling::default();
    Handling {
        radius: number("radius", usual.radius),
        top_speed: number("topspeed", usual.top_speed),
        throttle: number("throttle", usual.throttle * 100.0) / 100.0,
        turn_speed: number("turnspeed", usual.turn_speed),
        turn: number("turn", usual.turn * 100.0) / 100.0,
    }
}

#[cfg(test)]
mod tests {
    use super::{Handling, StuckPolicy, native_combat_sign, native_handling, weapon_intent};
    use crate::battle::ai_tactics::Rect;
    use bevy::prelude::{Vec2, Vec3};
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
    fn reads_route_settings_without_changing_the_combat_side() {
        let bindings = r#"
    # list.append( ("Bear", "Chopper", {'radius': 2}) )
    list.append( ("BEAR", "Chopper", { 'radius':1.4, 'topspeed' : 9, 'throttle': 110, 'turnspeed':1.0, 'turn':20, 'nose': math.pi }) )
    list.append( ("Scout", "Flipper", { 'topspeed':12.0, 'turnspeed':2.0 }) )
"#;
        assert_eq!(
            native_handling(bindings, "Bear"),
            Handling {
                radius: 1.4,
                top_speed: 9.,
                throttle: 1.1,
                turn_speed: 1.,
                turn: 0.2,
            }
        );
        assert_eq!(native_combat_sign(bindings, "Bear"), Some(-1.));
        assert_eq!(
            native_handling(bindings, "Scout").turn,
            Handling::default().turn
        );
        assert_eq!(native_handling(bindings, "New robot"), Handling::default());
    }
    #[test]
    fn reads_original_combat_facing_without_running_python() {
        let bindings = "# list.append( (\"Dummy\", \"Rammer\", {'nose': math.pi}) )\nlist.append( (\"BackSlash\", \"Flipper\", { 'nose' : math.pi, 'weapons': (16, 17) }) )\nlist.append( (\"Scout\", \"Flipper\", {}) )";
        assert_eq!(native_combat_sign(bindings, "backslash"), Some(-1.0));
        assert_eq!(native_combat_sign(bindings, "Scout"), Some(1.0));
        assert_eq!(native_combat_sign(bindings, "Dummy"), None);
    }
}
