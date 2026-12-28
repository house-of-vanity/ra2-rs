//! How the original's Flipper, Chopper and Poker robots fight: `Engage` in AI/Tactics.py brings
//! the weapon to the enemy, and they fire while an enemy is in their Smart Zone, an invisible box
//! beside the weapon. What they do without weapons is in `ai_charge`.
use super::{
    ai_charge::{Charge, Field},
    ai_righting::Righting,
};
use crate::{editor::catalog::Catalog, gameplay::RobotBody};
use arena_core::{health::Health, mechanism::Rig, robot::RobotDefinition};
use bevy::prelude::*;
use bevy_rapier3d::{parry::query::intersection_test, prelude::Collider, rapier::math::Pose};
use std::{collections::BTreeMap, f32::consts::FRAC_PI_2};

/// The robot's class and arguments in AI/Bindings.py. The name has to be exactly the same, as in
/// `createAIForRobot`: a robot that somebody else built keeps our own behavior.
pub(super) fn binding<'a>(bindings: &'a str, robot: &str) -> Option<(&'a str, &'a str)> {
    let line = bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
        .find(|line| line.split('"').nth(1) == Some(robot))?;
    let mut parts = line.splitn(5, '"').skip(3);
    Some((parts.next()?, parts.next()?))
}
/// One argument: a single value, or what a list has between its brackets.
fn argument<'a>(arguments: &'a str, name: &str) -> Option<&'a str> {
    let (_, value) = arguments.split_once(&format!("'{name}'"))?;
    let value = value.trim_start_matches([' ', ':']);
    Some(match value.strip_prefix(['(', '[']) {
        Some(list) => list.split([')', ']']).next()?,
        None => value.split([',', '}']).next()?.trim(),
    })
}

/// `AimToHeading` and `DriveToWaypoints` in AI/__init__.py, asked once per tick. They push
/// harder every time the robot is still too slow. Controls are percent. Like the scripts it counts
/// in 64 bits, or some results would end up on the other side of a whole percent.
pub(super) struct Driver {
    car: bool,
    radius: f64,
    top_speed: f64,
    max_throttle: f64,
    turn_speed: f64,
    max_turn: f64,
    throttle: f64,
    turn: f64,
}
impl Driver {
    pub fn new(arguments: &str) -> Self {
        let number = |name, usual| {
            let value = argument(arguments, name).and_then(|value| value.parse().ok());
            value.unwrap_or(usual)
        };
        Self {
            car: argument(arguments, "car") == Some("True"),
            radius: number("radius", 1.),
            top_speed: number("topspeed", 4.),
            max_throttle: number("throttle", 100.),
            turn_speed: number("turnspeed", 2.5),
            max_turn: number("turn", 60.),
            // The scripts copy these before they read the robot's own limits.
            throttle: 100.,
            turn: 60.,
        }
    }
    /// The more the robot still has to turn, the slower.
    pub fn throttle(&mut self, distance: f32, heading: f32, speed: f32) -> f64 {
        let [distance, heading, speed] = [distance, heading.abs(), speed].map(f64::from);
        if distance < speed.abs() && heading > 0.4 || speed >= self.top_speed {
            self.throttle = self.max_throttle;
            return 0.;
        }
        let share = 0.5 - heading.min(0.4);
        if speed < share * self.top_speed {
            self.throttle += self.max_throttle * 0.1;
        }
        (share * self.throttle).min(100.)
    }
    pub fn turn(&mut self, heading: f32, turning: f32) -> f64 {
        let [heading, turning] = [heading, turning].map(f64::from);
        if heading.abs() <= 0.05 || turning.abs() >= self.turn_speed {
            self.turn = self.max_turn;
            return 0.;
        }
        let turning = turning * heading.signum();
        if turning * 0.125 > heading.abs() {
            // It would be past the enemy at the next tick.
            self.turn = self.max_turn;
        }
        let share = heading.abs().min(1.75) / 1.5;
        // The original cuts the speed that it wants down to a whole number.
        if turning < (share * self.turn_speed).trunc() {
            self.turn += self.max_turn;
        }
        // It cuts the turn down to a whole percent as well.
        (share * self.turn).trunc().min(100.) * heading.signum()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Flipper,
    Chopper,
    Poker,
    Rammer,
    Pusher,
}
struct Zone {
    component: usize,
    body: usize,
    /// In the frame of the body that carries it.
    shape: Collider,
}
/// What the robot does until it next thinks.
#[derive(Clone, Copy, PartialEq)]
enum Move {
    /// It aims its weapons.
    Aim,
    /// It has just lost its last weapon. Until the next thought the scripts go on with the next
    /// move in their list. That is `Invert`, although the robot stands on its wheels.
    Wait,
    Charge,
}
/// A robot with a part in the zone.
struct Caught {
    robot: u32,
    chassis: bool,
    upside_down: bool,
    position: Vec3,
}
/// How the robot moves, and where its enemy is. Angles go from its front to the side that it
/// turns to with a positive `turning`.
pub(super) struct Approach<'a> {
    pub enemy: u32,
    /// Angle and distance to the enemy, and to the next point on the way there.
    pub aim: (f32, f32),
    pub way: (f32, f32),
    /// The way leads around something: follow it even when the enemy is near.
    pub detour: bool,
    pub speed: f32,
    pub turning: f32,
    pub upside_down: bool,
    pub field: Field<'a>,
}

pub(super) struct Engage {
    class: Class,
    zone: Option<Zone>,
    /// Controllers. The script presses the first input of a trigger.
    triggers: Vec<usize>,
    forward: usize,
    left_right: usize,
    weapons: Vec<usize>,
    doing: Move,
    /// `false` where charging is too dangerous.
    charges: bool,
    charge: Charge,
    invertible: bool,
    /// Angle from the usual front to the one of a robot that is built sideways.
    pub side: f32,
    driver: Driver,
    caught: Vec<Caught>,
    /// The Poker's next trigger, and the tick from which it may press that.
    next: usize,
    ready: u32,
    /// Where and when a robot was seen on its back. `None` for one that drives like that.
    overturned: BTreeMap<u32, Option<(Vec3, u32)>>,
    /// Throttle and turn since the last tick, in percent.
    controls: Option<(f64, f64)>,
    /// The enemy is where the weapon reaches it: the robot only turns.
    pub aiming: bool,
}
impl Engage {
    /// `None` for a robot whose script fights in another way, for one that no script knows, and
    /// for one whose controls are not those that its script presses.
    pub fn new(
        bindings: &str,
        robot: &RobotDefinition,
        rig: &Rig,
        catalog: &Catalog,
        charges: bool,
    ) -> Option<Self> {
        let mut engage = Self::parse(bindings, robot)?;
        engage.charges = charges;
        engage.zone = engage.zone(robot, rig, catalog);
        Some(engage)
    }
    fn parse(bindings: &str, robot: &RobotDefinition) -> Option<Self> {
        let (class, arguments) = binding(bindings, &robot.name)?;
        let (class, trigger) = match class {
            "Flipper" => (Class::Flipper, "Flip"),
            "Chopper" => (Class::Chopper, "Fire"),
            "Poker" => (Class::Poker, "Fire"),
            "Rammer" => (Class::Rammer, ""),
            "Pusher" => (Class::Pusher, ""),
            _ => return None,
        };
        let controller = |name: &str| {
            let name = name.trim_matches([' ', '"', '\'']);
            let keys = if ["Forward", "LeftRight"].contains(&name) {
                2
            } else {
                1
            };
            robot.controllers.iter().position(|c| {
                c.name.trim_start_matches("Name:").trim() == name && c.keys.len() == keys
            })
        };
        let list = |name, usual| {
            let list = argument(arguments, name).unwrap_or(usual).split(',');
            list.filter(|item| !item.trim().is_empty())
        };
        let side = match argument(arguments, "nose")
            .unwrap_or_default()
            .replace(' ', "")
            .as_str()
        {
            "math.pi/2" => FRAC_PI_2,
            "-math.pi/2" => -FRAC_PI_2,
            _ => 0.,
        };
        Some(Self {
            class,
            zone: None,
            triggers: list("triggers", trigger)
                .map(controller)
                .collect::<Option<_>>()?,
            forward: controller("Forward")?,
            left_right: controller("LeftRight")?,
            weapons: list("weapons", "")
                .filter_map(|i| i.trim().parse().ok())
                .collect(),
            doing: match class {
                Class::Rammer | Class::Pusher => Move::Charge,
                _ => Move::Aim,
            },
            charges: true,
            charge: Charge::default(),
            invertible: argument(arguments, "invertible") == Some("True"),
            side,
            driver: Driver::new(arguments),
            caught: vec![],
            next: 0,
            ready: 0,
            overturned: BTreeMap::new(),
            controls: None,
            aiming: false,
        })
    }
    fn zone(&self, robot: &RobotDefinition, rig: &Rig, catalog: &Catalog) -> Option<Zone> {
        let name = match self.class {
            Class::Flipper => "flip",
            _ => "weapon",
        };
        let component = robot.components.iter().position(|p| {
            p.class == "SmartZone" && p.settings.get("zone").is_some_and(|z| z == name)
        })?;
        let robot = catalog.freeze(robot).ok()?;
        let body = rig.component_bodies[component];
        let frame = ra2_formats::pose::body_frames(rig).ok()?[body].inverse()
            * robot.assembly.parts[component].transform;
        let model = &robot.models[component].model;
        let corners: Vec<_> = model
            .objects
            .iter()
            .flat_map(|object| object.positions())
            .map(|corner| frame.transform_point3(corner))
            .collect();
        Some(Zone {
            component,
            body,
            shape: Collider::convex_hull(&corners)?,
        })
    }
    /// It has a zone to look into: `update` needs the other robots.
    pub fn looks(&self) -> bool {
        self.zone.is_some()
    }
    pub fn is_car(&self) -> bool {
        self.driver.car
    }
    /// It has weapons to aim, at least at first.
    pub fn has_weapons(&self) -> bool {
        !self.weapons.is_empty()
    }
    /// Its script drives it. Known after `update`.
    pub fn drives(&self) -> bool {
        self.doing == Move::Aim || self.charges
    }
    /// The enemy that it chose to charge at the last thought.
    pub fn target(&self) -> Option<u32> {
        (self.doing == Move::Charge).then_some(self.charge.target)?
    }
    /// Call once per physics step, and then `drive`. Returns the controllers to press. A weapon
    /// that is still in its stroke ignores them, so a robot that stays in the zone is hit again
    /// and again.
    pub fn update(
        &mut self,
        righting: &mut Righting,
        health: &Health,
        bodies: &[Entity],
        others: &[(u32, Vec<Entity>)],
        solids: &Query<(&Transform, &Collider), With<RobotBody>>,
    ) -> Vec<usize> {
        let armed = self.weapons.iter().any(|&weapon| attached(health, weapon));
        // The scripts check that when they lose a part, whichever it is.
        if self.doing == Move::Aim && !armed && health.parts.iter().any(|part| !part.attached) {
            self.doing = if self.charges {
                Move::Wait
            } else {
                Move::Charge
            };
        }
        let Some(tick) = righting.clock.tick() else {
            return vec![];
        };
        if self.doing == Move::Wait && !righting.over {
            // The three scripts with weapons press all triggers in the first of 8 ticks.
            let presses = righting.handle().is_multiple_of(8);
            return if presses {
                self.triggers.clone()
            } else {
                vec![]
            };
        }
        self.look(health, bodies, others, solids);
        if armed { self.fire(tick) } else { vec![] }
    }
    /// Which robots have a part in the zone (`GetZoneContents`). In a team match that can be an
    /// ally: the original fires at it as well.
    fn look(
        &mut self,
        health: &Health,
        bodies: &[Entity],
        others: &[(u32, Vec<Entity>)],
        solids: &Query<(&Transform, &Collider), With<RobotBody>>,
    ) {
        self.caught.clear();
        if let Some(zone) = &self.zone
            && attached(health, zone.component)
            && let Some((own, _)) = bodies
                .get(zone.body)
                .and_then(|body| solids.get(*body).ok())
        {
            let inside = |body: &Entity| {
                let pose = |t: &Transform| Pose::from_parts(t.translation, t.rotation);
                solids.get(*body).is_ok_and(|(at, shape)| {
                    intersection_test(
                        &pose(own),
                        zone.shape.raw.as_ref(),
                        &pose(at),
                        shape.raw.as_ref(),
                    )
                    .is_ok_and(|test| test.intersecting)
                })
            };
            for (robot, parts) in others.iter().filter(|(_, parts)| parts[0] != bodies[0]) {
                if let Ok((pose, _)) = solids.get(parts[0])
                    && parts.iter().any(inside)
                {
                    self.caught.push(Caught {
                        robot: *robot,
                        chassis: inside(&parts[0]),
                        upside_down: pose.up().y < 0.,
                        position: pose.translation,
                    });
                }
            }
        }
    }
    fn fire(&mut self, tick: u32) -> Vec<usize> {
        match self.class {
            _ if self.caught.is_empty() => vec![],
            Class::Rammer | Class::Pusher => vec![],
            Class::Chopper => self.triggers.clone(),
            Class::Flipper => {
                let mut helpless = true;
                for enemy in &self.caught {
                    helpless &=
                        enemy.upside_down && !drives_overturned(&mut self.overturned, enemy, tick);
                }
                if helpless {
                    vec![]
                } else {
                    self.triggers.clone()
                }
            }
            Class::Poker if tick < self.ready || self.triggers.is_empty() => vec![],
            Class::Poker => {
                self.ready = tick + 4;
                self.next += 1;
                vec![self.triggers[(self.next - 1) % self.triggers.len()]]
            }
        }
    }
    /// Drives with the robot's own controls, as the scripts do.
    pub fn press(&self, samples: &mut [Vec<f32>], fired: &[usize], drive: Option<(f32, f32)>) {
        for &trigger in fired {
            samples[trigger][0] = 1.;
        }
        if let Some((throttle, turn)) = drive {
            for (axis, value) in [(self.forward, throttle), (self.left_right, -turn)] {
                samples[axis] = vec![value.max(0.), (-value).max(0.)];
            }
        }
    }
    /// Up to the enemy until its chassis is in the zone, then only aim. Returns throttle and
    /// turn from -1 to 1. `kept` is the enemy from the last thought, if that isn't the one to
    /// choose now.
    pub fn drive(
        &mut self,
        approach: Option<Approach>,
        kept: Option<Approach>,
        righting: &mut Righting,
    ) -> Option<(f32, f32)> {
        let controls = approach.map(|to| {
            if righting.clock.tick().is_some() {
                let to = kept.as_ref().unwrap_or(&to);
                self.controls = Some(self.steer(to, righting));
            }
            // It also chooses when it comes back from something else.
            if self.doing == Move::Charge && self.charge.target.is_none()
                || self.doing != Move::Aim && righting.clock.thinks()
            {
                // The Rammer never pushes, whatever happens to it.
                let pushes = self.class != Class::Rammer;
                self.charge.think(to.enemy, &to.field, pushes);
            }
            // It waits for its first tick.
            self.controls.unwrap_or_default()
        });
        if controls.is_none() {
            self.aiming = false;
            self.charge.target = None;
            self.controls = None;
        }
        if self.doing == Move::Wait && righting.clock.thinks() {
            self.doing = Move::Charge;
        }
        // The engine takes whole percent.
        let share = |percent: f64| (percent.trunc() / 100.) as f32;
        controls.map(|(throttle, turn)| (share(throttle), share(turn)))
    }
    fn steer(&mut self, to: &Approach, righting: &mut Righting) -> (f64, f64) {
        let caught = self.caught.iter().find(|c| c.robot == to.enemy);
        self.aiming = self.doing == Move::Aim
            && !to.detour
            && (f64::from(to.aim.1) <= self.driver.radius
                || caught.is_some_and(|enemy| enemy.chassis));
        let (speed, top_speed) = (f64::from(to.speed), self.driver.top_speed);
        let mut controls = if self.doing != Move::Aim {
            let way = to.detour.then_some(to.way);
            if self.doing == Move::Wait || righting.over || self.charge.target.is_none() {
                (0., 0.)
            } else if let Some(controls) =
                self.charge
                    .drive(&to.field, &mut self.driver, way, to.speed, to.turning)
            {
                controls
            } else {
                righting.clock.think();
                (0., 0.)
            }
        } else if self.aiming {
            let brake = caught.is_some() && speed > top_speed / 2.;
            let throttle = if brake {
                -self.driver.max_throttle.min(100.)
            } else {
                0.
            };
            (throttle, self.driver.turn(to.aim.0, to.turning))
        } else {
            let throttle = self.driver.throttle(to.way.1, to.way.0, to.speed);
            (throttle, self.driver.turn(to.way.0, to.turning))
        };
        if righting.clock.thinks() {
            // `Think` lets go once a second. Without that the next rule keeps a car that turns
            // going backwards for seconds.
            controls = (0., 0.);
        }
        // A car can only turn while it rolls.
        if let Some((throttle, turn)) = self.controls
            && self.driver.car
            && turn != 0.
            && speed != 0.
            && speed.abs() < top_speed / 3.
        {
            controls.0 = (throttle + 10. * speed.signum()).clamp(-100., 100.);
        }
        if self.invertible && to.upside_down {
            controls = (-controls.0, -controls.1);
        }
        controls
    }
}
fn attached(health: &Health, component: usize) -> bool {
    health
        .parts
        .get(component)
        .is_some_and(|part| part.attached)
}
/// Whether a robot on its back has driven 3 m within 10 seconds (`CanDriveUpsideDown`).
fn drives_overturned(
    seen: &mut BTreeMap<u32, Option<(Vec3, u32)>>,
    enemy: &Caught,
    tick: u32,
) -> bool {
    let now = Some((enemy.position, tick));
    let known = seen.entry(enemy.robot).or_insert(now);
    if let Some((position, since)) = *known {
        if tick - since > 80 {
            *known = now;
        } else if position.distance(enemy.position) > 3. {
            *known = None;
        }
    }
    known.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::ai_righting::TICK;
    use arena_core::robot::Controller;
    const BINDINGS: &str = r#"
        #list.append( ("Lifter", "Chopper", {}) )
        list.append( ("Lifter", "Flipper", { 'radius':1.5, 'car': True, 'topspeed' : 12.0, 'turn': 20, 'weapons': (9,) }) )
        list.append( ("Axes", "Chopper", { 'triggers': ['Left', "Right"], 'weapons': (13, 14) }) )
        list.append( ("Fists", "Poker", { 'triggers' : ["Left", "Right"], 'turnspeed' : 1.5 }) )
        list.append( ("Miswired", "Chopper", { 'triggers': ["Left", "Lift"] }) )
        list.append( ("Ram", "Rammer", { 'nose': -math.pi / 2, 'invertible': True }) )
        list.append( ("Dog", "Pusher", { 'turnspeed': 2.0 }) )
        list.append( ("Truck", "Spinner", {}) )"#;

    fn engage(name: &str) -> Option<Engage> {
        let mut robot = arena_core::editor::Workshop::new().robot;
        robot.name = name.into();
        let controls = [
            ("Left", 1),
            ("Right", 1),
            ("Flip", 1),
            ("Forward", 2),
            ("LeftRight", 2),
        ];
        robot.controllers = controls
            .map(|(name, keys)| Controller {
                name: format!("Name: {name}"),
                position: [0, 0],
                kind: 1,
                keys: vec![vec![]; keys],
            })
            .into();
        Engage::parse(BINDINGS, &robot)
    }
    /// The enemy is that far away, a little to the side.
    fn approach(distance: f32, speed: f32, detour: bool) -> Approach<'static> {
        let way = (0.105, distance);
        Approach {
            enemy: 2,
            aim: way,
            way,
            detour,
            speed,
            turning: 0.,
            upside_down: false,
            field: Field {
                me: Vec3::ZERO,
                enemy: (Vec2::from_angle(0.105) * distance).extend(0.).xzy(),
                front: Vec2::X,
                trap: None,
                walls: &[],
                traps: &[],
                bounds: None,
            },
        }
    }
    fn enemy(upside_down: bool, x: f32) -> Caught {
        Caught {
            robot: 2,
            chassis: false,
            upside_down,
            position: Vec3::X * x,
        }
    }

    #[test]
    fn the_bindings_say_how_a_robot_fights() {
        let lifter = engage("Lifter").unwrap();
        assert_eq!((lifter.triggers, lifter.weapons), (vec![2], vec![9]));
        let driver = lifter.driver;
        assert_eq!((driver.car, driver.radius), (true, 1.5));
        assert_eq!((driver.top_speed, driver.turn_speed), (12., 2.5));
        assert_eq!((driver.max_turn, driver.max_throttle), (20., 100.));
        let axes = engage("Axes").unwrap();
        assert_eq!((axes.triggers, axes.weapons), (vec![0, 1], vec![13, 14]));
        assert_eq!(engage("Fists").unwrap().driver.turn_speed, 1.5);
        for other in ["Truck", "Own design", "lifter", "Miswired"] {
            assert!(engage(other).is_none(), "{other}");
        }
    }
    /// The zone reaches from 1 to 2 m in front of the robot. An enemy is 1 m long.
    #[test]
    fn only_what_touches_the_zone_is_caught() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        let mut body = |at: Vec3| {
            let half = 0.5;
            world
                .spawn((
                    RobotBody,
                    Transform::from_translation(at),
                    Collider::cuboid(half, half, half),
                ))
                .id()
        };
        let own = [body(Vec3::ZERO)];
        let far = Vec3::X * 9.;
        let others = [
            // Just inside and just outside.
            (2, vec![body(Vec3::NEG_Z * 2.45)]),
            (3, vec![body(Vec3::NEG_Z * 2.55)]),
            (4, vec![body(vec3(0.95, 0., -1.5))]),
            (5, vec![body(vec3(1.05, 0., -1.5))]),
            // Only its weapon is inside.
            (6, vec![body(far), body(Vec3::NEG_Z * 1.5)]),
            (1, own.to_vec()),
        ];
        let part = arena_core::health::PartHealth::new(10., true);
        let mut health = Health {
            parts: vec![part; 2],
            ..default()
        };
        let mut robot = engage("Axes").unwrap();
        robot.zone = Some(Zone {
            component: 1,
            body: 0,
            shape: Collider::convex_hull(
                [-0.5, 0.5]
                    .map(|x| [-1., -2.].map(|z| [-0.5, 0.5].map(|y| vec3(x, y, z))))
                    .as_flattened()
                    .as_flattened(),
            )
            .unwrap(),
        });
        let mut state =
            SystemState::<Query<(&Transform, &Collider), With<RobotBody>>>::new(&mut world);
        let mut look = |health: &Health| {
            robot.look(health, &own, &others, &state.get(&world).unwrap());
            let caught = robot.caught.iter();
            caught.map(|c| (c.robot, c.chassis)).collect::<Vec<_>>()
        };
        assert_eq!(look(&health), [(2, true), (4, true), (6, false)]);
        health.parts[1].attached = false;
        assert_eq!(look(&health), []);
    }
    #[test]
    fn each_class_has_its_own_way_to_fire() {
        // An enemy that stays on its wheels, one on its back, and one that drives like that.
        let upright: fn(u32) -> Caught = |_| enemy(false, 0.);
        let helpless: fn(u32) -> Caught = |_| enemy(true, 0.);
        let drives: fn(u32) -> Caught = |tick| enemy(true, tick as f32);
        for (robot, enemy, wanted) in [
            ("Lifter", upright, [&[2][..]; 6]),
            ("Lifter", helpless, [&[]; 6]),
            ("Lifter", drives, [&[], &[], &[], &[], &[2], &[2]]),
            ("Axes", helpless, [&[0, 1]; 6]),
            ("Fists", helpless, [&[0], &[], &[], &[], &[1], &[]]),
        ] {
            let mut robot_ = engage(robot).unwrap();
            assert!(robot_.fire(0).is_empty(), "{robot} fires at nobody");
            for (tick, wanted) in (1..).zip(wanted) {
                robot_.caught = vec![enemy(tick)];
                assert_eq!(robot_.fire(tick), wanted, "{robot} at tick {tick}");
            }
        }
    }
    #[test]
    fn it_drives_up_until_the_chassis_is_in_the_zone_and_then_only_aims() {
        // Distance, speed, part in the zone, chassis in the zone, detour: throttle, only aims.
        for (distance, speed, part, chassis, detour, throttle, aims) in [
            (5., 1.6, false, false, false, 0.39, false),
            (2., 1.6, true, false, false, 0.39, false),
            (2., 1.6, true, true, false, 0., true),
            (2., 2.5, true, true, false, -1., true),
            (2., 1.6, true, true, true, 0.39, false),
            (0.9, 1.6, false, false, false, 0., true),
        ] {
            let mut axes = engage("Axes").unwrap();
            let mut righting = Righting::new("", "");
            (0..TICK).for_each(|_| righting.clock.advance());
            axes.caught.extend(part.then(|| Caught {
                chassis,
                ..enemy(false, 0.)
            }));
            let approach = approach(distance, speed, detour);
            let (forward, turn) = axes.drive(Some(approach), None, &mut righting).unwrap();
            assert!(
                (forward - throttle).abs() < 1e-6,
                "{distance} {speed}: {forward}"
            );
            assert_eq!((axes.aiming, turn > 0.), (aims, true), "{distance} {speed}");
            let mut keys = vec![vec![0.], vec![0.], vec![0.], vec![0.; 2], vec![0.; 2]];
            axes.press(&mut keys, &[1], Some((forward, turn)));
            let pressed = [vec![forward.max(0.), (-forward).max(0.)], vec![0., turn]];
            assert_eq!(
                (&keys[..3], &keys[3..]),
                (&[vec![0.], vec![1.], vec![0.]][..], &pressed[..])
            );
            assert!(axes.drive(None, None, &mut righting).is_none() && !axes.aiming);
        }
    }
    /// A robot and its clock, step by step in the order of `ai::update`.
    struct Script {
        engage: Engage,
        righting: Righting,
        health: Health,
        world: World,
    }
    impl Script {
        fn new(robot: &str) -> Self {
            Self {
                engage: engage(robot).unwrap(),
                righting: Righting::new(BINDINGS, robot),
                health: Health {
                    parts: vec![arena_core::health::PartHealth::new(10., true); 15],
                    ..default()
                },
                world: World::new(),
            }
        }
        /// Throttle, turn and trigger.
        fn step(&mut self, approach: Option<Approach>, over: bool) -> (f32, f32, bool) {
            use bevy::ecs::system::SystemState;
            let mut state = SystemState::<Query<(&Transform, &Collider), With<RobotBody>>>::new(
                &mut self.world,
            );
            let solids = state.get(&self.world).unwrap();
            let fired = self
                .engage
                .update(&mut self.righting, &self.health, &[], &[], &solids);
            let drive = self.engage.drive(approach, None, &mut self.righting);
            let up = self.righting.update(over).map(|up| (up.forward, up.turn));
            let (forward, turn) = up.or(drive).unwrap_or_default();
            (forward, turn, self.righting.fires() || !fired.is_empty())
        }
        /// The throttle in each of these ticks. It stays the same within one.
        fn ticks<'a>(
            &mut self,
            ticks: std::ops::Range<u32>,
            approach: impl Fn(u32) -> Approach<'a>,
        ) -> Vec<f32> {
            let mut throttles = vec![];
            for tick in ticks {
                let run: Vec<_> = (0..TICK)
                    .map(|_| self.step(Some(approach(tick)), false).0)
                    .collect();
                assert!(run.iter().all(|now| *now == run[0]), "tick {tick}: {run:?}");
                throttles.push(run[0]);
            }
            throttles
        }
    }
    #[test]
    fn once_a_second_it_lets_go_and_a_car_drives_on() {
        // The first tick only thinks, and every eighth one after it.
        for (robot, wanted) in [
            // Held up, it pushes harder.
            (
                "Axes",
                [0., 0.43, 0.47, 0.51, 0.55, 0.59, 0.63, 0.67, 0., 0.75],
            ),
            // A car that turns goes on the way it rolls, until it lets go of the steering.
            (
                "Lifter",
                [0., 0.43, 0.33, 0.23, 0.13, 0.03, -0.06, -0.16, -0.26, 0.75],
            ),
        ] {
            let at = |tick| approach(5., if tick < 2 { 0. } else { -1. }, false);
            let throttles = Script::new(robot).ticks(0..10, at);
            for (tick, (throttle, wanted)) in throttles.iter().zip(wanted).enumerate() {
                let off: f32 = throttle - wanted;
                assert!(off.abs() < 1e-6, "{robot} {tick}: {throttle}");
            }
        }
    }
    #[test]
    fn a_robot_without_weapons_charges() {
        // This one also drives on its back, the other way round.
        for sign in [1., -1.] {
            let mut ram = Script::new("Ram");
            assert!(!ram.engage.looks());
            for step in 0..20 * TICK {
                let mut to = approach(8., 3., false);
                to.upside_down = sign < 0.;
                // It loses sight of the enemy for a while, and starts over at the next tick.
                let lost = (12 * TICK + 5..13 * TICK + 5).contains(&step);
                let (throttle, turn, _) = ram.step((!lost).then_some(to), sign < 0.);
                let waits =
                    (step / TICK).is_multiple_of(8) || (12 * TICK + 5..14 * TICK).contains(&step);
                assert_eq!(throttle, if waits { 0. } else { sign }, "{step}");
                assert_eq!(turn * sign > 0., !waits, "{step}: {turn}");
            }
        }
        assert_eq!(engage("Ram").unwrap().side, -FRAC_PI_2);
    }
    #[test]
    fn the_last_weapon_is_missed_at_the_next_thought() {
        // Loses its weapons before this tick: charges from that one.
        for (lost, charges) in [(1, 9), (2, 9), (7, 9), (8, 9), (9, 17)] {
            let mut axes = Script::new("Axes");
            let far = |_| approach(8., 3., false);
            axes.ticks(0..lost, far);
            axes.health.parts[13].attached = false;
            axes.health.parts[14].attached = false;
            let mut fired = vec![];
            for tick in lost..charges + 1 {
                for step in 0..TICK {
                    let (throttle, turn, fire) = axes.step(Some(far(tick)), false);
                    assert_eq!(throttle == 1., tick == charges, "{lost}: {tick} {step}");
                    assert_eq!(turn != 0., tick == charges, "{lost}: {tick} {step}");
                    fired.extend(fire.then_some((tick, step)));
                }
            }
            // `Invert` presses the triggers once.
            assert_eq!(fired, [(lost, 0)]);
        }
        // With one left it goes on as before.
        let mut axes = Script::new("Axes");
        axes.health.parts[13].attached = false;
        let mut whole = Script::new("Axes");
        let near = |_| approach(5., 1., false);
        assert_eq!(axes.ticks(0..20, near), whole.ticks(0..20, near));
    }
    #[test]
    fn it_presses_on_while_it_gets_up_without_weapons() {
        // Loses its weapons before tick 8, in which it notices that it is on its back. It is up
        // again in tick 16, or stays there.
        for up in [16, 99] {
            let mut axes = Script::new("Axes");
            let mut fired = vec![];
            for step in 0..20 * TICK {
                let tick = step / TICK;
                if tick == 8 {
                    axes.health.parts[13].attached = false;
                    axes.health.parts[14].attached = false;
                }
                let over = (8..up).contains(&tick);
                let (throttle, _, fire) = axes.step(Some(approach(8., 3., false)), over);
                assert!(tick < 8 || (throttle == 1.) == (tick > up), "{up}: {step}");
                fired.extend(fire.then_some(step));
            }
            assert_eq!(fired, [8 * TICK, 16 * TICK], "{up}");
        }
    }
    #[test]
    fn a_robot_that_never_had_weapons_misses_them_with_the_first_part() {
        let mut axes = Script::new("Axes");
        axes.engage.weapons.clear();
        let far = |_| approach(8., 3., false);
        assert!(axes.ticks(0..12, far).iter().all(|throttle| *throttle < 1.));
        axes.health.parts[3].attached = false;
        assert_eq!(axes.ticks(12..18, far), [0., 0., 0., 0., 0., 1.]);
    }
    #[test]
    fn a_charge_stays_with_its_enemy_until_the_next_thought() {
        let mut ram = Script::new("Ram");
        let mut turns = vec![];
        for step in 0..18 * TICK {
            // From tick 3 on another enemy, on the other side, is the one to choose.
            let mut other = approach(8., 3., false);
            other.enemy = 3;
            other.field.enemy.z = -other.field.enemy.z;
            let first = || approach(8., 3., false);
            let (chosen, kept) = if step < 3 * TICK {
                (first(), None)
            } else {
                (other, (ram.engage.target() == Some(2)).then(first))
            };
            let drive = ram.engage.drive(Some(chosen), kept, &mut ram.righting);
            ram.righting.update(false);
            if step % TICK == 0 {
                turns.push(drive.unwrap().1.signum() * f32::from(drive.unwrap().1 != 0.));
            }
        }
        let wanted = [&[0.][..], &[1.; 7], &[0.], &[-1.; 7], &[0., -1.]].concat();
        assert_eq!(turns, wanted);
    }
    #[test]
    fn after_a_push_that_ends_early_it_thinks_at_once() {
        for early in 1..8 {
            let mut dog = Script::new("Dog");
            // The enemy is 2 m ahead, and then less than 1 m from the trap.
            let at = |tick| {
                let mut to = approach(2., 1., false);
                let gap = if tick == early { 0.9 } else { 9. };
                to.field.trap = Some(vec3(2. + 9., 0., 0.));
                to.field.enemy = vec3(11. - gap, 0., 0.);
                to.field.me = to.field.enemy - Vec3::X * 2.;
                to.field.front = Vec2::X;
                to
            };
            let throttles = dog.ticks(0..20, at);
            let rests = (0..20).filter(|tick| throttles[*tick] == 0.);
            let wanted = (early as usize..20).step_by(8);
            assert!(rests.eq([0].into_iter().chain(wanted)), "{throttles:?}");
            // Whether it is on its back is seen at once, too.
            let mut dog = Script::new("Dog");
            dog.ticks(0..early, at);
            for _ in 0..TICK {
                dog.step(Some(at(early)), true);
            }
            assert!(dog.righting.over);
        }
    }
    #[test]
    fn a_held_up_robot_pushes_harder_and_lets_go_near_the_goal() {
        let mut driver = engage("Axes").unwrap().driver;
        // Heading and turning speed, one tick after the other.
        for (heading, turning, wanted) in [
            (-0.75, 0., -60.),
            (-0.75, 0., -90.),
            (-0.75, 0., -100.),
            (0.04, 0., 0.),
            (1.5, 2.6, 0.),
            (1.5, 2.4, 60.),
            (0.25, 2.4, 10.),
            // 2.4 percent is cut down.
            (0.06, 0., 2.),
        ] {
            let turn = driver.turn(heading, turning);
            assert!((turn - wanted).abs() < 1e-6, "{heading} {turning}: {turn}");
        }
        // Distance, heading and speed.
        for (distance, heading, speed, wanted) in [
            (6., 0., 3., 50.),
            (6., -2., 3., 10.),
            (2., 1., 3., 0.),
            (6., 0., 4., 0.),
            (6., 0., 0., 55.),
            (6., 0., 0., 60.),
        ] {
            let throttle = driver.throttle(distance, heading, speed);
            assert!((throttle - wanted).abs() < 1e-6, "{distance}: {throttle}");
        }
        // With 20 percent it would be 0.8 percent, so the robot no longer turns.
        let mut lifter = engage("Lifter").unwrap().driver;
        assert_eq!(lifter.turn(0., 0.), 0.);
        assert_eq!(lifter.turn(0.06, 0.), 0.);
        assert_eq!(lifter.turn(-0.08, 0.), -1.);
        // Percent that the scripts' own rounding decides.
        let mut fists = engage("Fists").unwrap().driver;
        assert_eq!(fists.turn(2., 1.4), 70.);
        assert_eq!(fists.throttle(6., 1., 3.).trunc(), 9.);
    }
}
