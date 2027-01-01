//! Wheels on the ground, after the original's wheel pass (4856f0). It pushes the chassis itself:
//! by the force of each motor, never by the load on a wheel, its radius or its speed.
//! Rapier carries the robot and rolls the wheels by plain contact friction.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Bodies of driven wheels have this friction in the original's memory (body +198),
/// whatever the model file says. The part file's `grip` scales the push instead.
pub(crate) const FRICTION: f32 = 0.3;
/// The original runs its wheel pass 60 times a second. Some of its terms are impulses per
/// pass, and this is the share of a pass that one step stands for.
const PASS: f32 = 60. * crate::STEP as f32;
/// A wheel counts as grounded for this long after its last touch (508080, 6a6080).
const HOLD: f32 = 0.2;
/// A listener of the original hears of at most one contact in this time (45ab90, 52d4f0).
const PAUSE: f32 = 1.;

#[derive(Clone)]
pub(crate) struct Tread {
    pub component: usize,
    pub axle: Vec3,
    pub center: Vec3,
    pub ground_reach: f32,
    pub grip: f32,
    pub resistance: f32,
    pub ground: Ground,
}
#[derive(Component, Default, Clone)]
pub(crate) struct Tyres(pub Vec<Tread>);

/// What a wheel stands on, a wall as much as a floor (507f90).
#[derive(Clone)]
pub(crate) struct Ground {
    /// Points away from the surface.
    normal: Vec3,
    /// Time since the last touch.
    since: f32,
    /// Time since each of the wheel's two listeners last heard of a contact (507ed6, 414d66).
    heard: [f32; 2],
}
impl Default for Ground {
    fn default() -> Self {
        Self {
            normal: Vec3::Y,
            since: HOLD,
            heard: [PAUSE; 2],
        }
    }
}
impl Ground {
    /// Takes the surfaces a wheel touches now, the floor first. Only a contact that a listener
    /// hears of gives the wheel its direction (508010), so the push turns up a wall late.
    fn update(&mut self, surfaces: &[Vec3]) {
        self.since += crate::STEP as f32;
        for time in &mut self.heard {
            *time += crate::STEP as f32;
        }
        for &normal in surfaces {
            self.since = 0.;
            if let Some(time) = self.heard.iter_mut().find(|time| **time >= PAUSE) {
                *time = 0.;
                self.normal = normal;
            }
        }
    }
    fn normal(&self) -> Option<Vec3> {
        (self.since < HOLD).then_some(self.normal)
    }
}

/// Push of a grounded wheel with grip 1, in newtons (4f57b0, 4f5800, 4f5780, 485580).
/// `force` is the second number of a motor's `power`. The original keeps whole per cents.
pub(crate) fn thrust(force: f32, drive: f32, supply: f32, health: f32) -> f32 {
    let percent = ((drive * 100.).round() * supply).trunc();
    let percent = (percent * (0.5 + 0.5 * health)).trunc();
    2. * (force * percent * 0.7).trunc()
}

/// The chassis body. Its mass alone sets drag and grip, not the mass of the whole robot.
struct Chassis {
    up: Vec3,
    centre: Vec3,
    velocity: Velocity,
    mass: f32,
    inverse_inertia: Mat3,
}
/// A wheel on the ground.
struct Wheel {
    at: Vec3,
    axle: Vec3,
    ground: Vec3,
    push: f32,
    resistance: f32,
}

/// What the original does to a chassis in one step (4856f0). `total` counts all its wheels.
fn pass(chassis: &Chassis, wheels: &[Wheel], total: usize, gravity: f32) -> ExternalImpulse {
    let Chassis {
        up,
        centre,
        velocity: Velocity { linear, angular },
        mass,
        inverse_inertia,
    } = *chassis;
    let dt = crate::STEP as f32;
    let share = mass / total as f32;
    let mut result = ExternalImpulse::default();
    let mut force = Vec3::ZERO;
    let mut turn = 0.;
    for wheel in wheels {
        let forward = wheel.axle.cross(wheel.ground).normalize_or_zero();
        let arm = wheel.at - centre;
        let slip = linear + angular.cross(arm);
        let push = forward * wheel.push;
        // Rolling resistance (6f3de8).
        force += push - forward * (0.5 * share * slip.dot(forward));
        turn += arm.cross(push).dot(up);
        // Sideways grip takes the chassis's own sideways speed, so a robot that turns
        // on the spot meets no resistance (485a06 to 485b9f).
        let sideways = linear.dot(wheel.axle).abs() * slip.dot(wheel.axle).signum();
        result += ExternalImpulse::at_point(
            wheel.axle * (-sideways * wheel.resistance * share * PASS),
            wheel.at,
            centre,
        );
    }
    // Air drag (6f3dec), a tenth of it off the ground, and a push down that grows with speed.
    let drag = if wheels.is_empty() { 0.1 } else { 1. };
    force -= linear * (drag * mass);
    force.y -= 2. * linear.length() * gravity;
    result.impulse += force * dt;
    if turn.abs() > 145. {
        // Taken about the chassis's own axis but applied about the world's (485c51).
        // A robot on its back therefore steers the other way round.
        result.torque_impulse += Vec3::Y * (turn * dt);
    } else if !wheels.is_empty() {
        // Wheels that do not steer damp the turn (485ca5). Implicit, so that it cannot reverse it.
        let damping = 0.05 * mass * wheels.len() as f32 / total as f32 * PASS;
        let inverse = up.dot(inverse_inertia * up);
        result.torque_impulse -= up * (angular.dot(up) * damping / (1. + damping * inverse));
    }
    // The ground takes any spin beyond 10 rad/s (485e04). By then the original has already added
    // the push of its step, a whole 1/60 s (522620), and the sideways grip. Two of our steps make
    // one of its, so each takes half, but from the spin that the original sees.
    let seen = angular + inverse_inertia * (result.torque_impulse / PASS);
    let spin = seen.length();
    if !wheels.is_empty() && spin > 10. {
        result.torque_impulse -= seen * ((spin - 10.) / spin * 0.1 * mass * PASS);
    }
    result
}

/// What Rapier needs on top. None of this is in the original.
fn steady(velocity: &Velocity, robot: &ReadWorldMassProperties, gravity: f32) -> ExternalImpulse {
    let dt = crate::STEP as f32;
    let mass = 1. / robot.effective_inv_mass.x.max(0.00001);
    let mut result = ExternalImpulse::default();
    // With this damping 49 of 128 robots ended up on their backs in matches, without it 58.
    for axis in [Vec3::X, Vec3::Z] {
        let damping = mass * dt;
        let inverse = axis.dot(robot.effective_world_inv_inertia * axis);
        result.torque_impulse -=
            axis * (velocity.angular.dot(axis) * damping / (1. + damping * inverse));
    }
    // Parry keeps the contact normal of a rolling wheel for up to a degree of its turn. The
    // normal leans along the roll by then, and that share of the weight would push an idle
    // robot on for ever.
    let lean = 1_f32.to_radians().sin() * gravity * dt;
    result.impulse -= velocity.linear.with_y(0.).clamp_length_max(lean) * mass;
    result
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn contacts(
    mut commands: Commands,
    host: Res<crate::garage::Garage>,
    battle: Option<Res<crate::battle::Session>>,
    contexts: Query<(
        &RapierConfiguration,
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    mut tyres: Query<&mut Tyres>,
    bodies: Query<(
        &Transform,
        Option<&Velocity>,
        Option<&ReadWorldMassProperties>,
    )>,
    mut impulses: Query<&mut ExternalImpulse>,
    mut joints: Query<&mut ImpulseJoint>,
) {
    for garage in instances(&host, battle.as_deref()) {
        let Ok((configuration, sim, colliders, rigids)) = contexts.get(garage.context) else {
            continue;
        };
        // Online prediction rebuilds its contacts without moving anything.
        if !configuration.physics_pipeline_active
            || matches!(configuration.simulation_mode, SimulationMode::CollisionOnly)
        {
            continue;
        }
        let Some((&root, rig)) = garage.bodies.first().zip(garage.rig.as_ref()) else {
            continue;
        };
        let Ok((chassis, Some(&velocity), Some(properties))) = bodies.get(root) else {
            continue;
        };
        if properties.effective_inv_mass.x <= 0. {
            continue;
        }
        // Each wheel as its body and its place among that body's treads.
        let mut treads = vec![];
        for (&entity, parts) in garage.bodies.iter().zip(&garage.damage.bodies) {
            let Ok(tyres) = tyres.get(entity) else {
                continue;
            };
            for (index, t) in tyres.0.iter().enumerate() {
                if garage.damage.health.operational(t.component)
                    && parts.solids.iter().any(|s| s.component == t.component)
                {
                    treads.push((entity, index));
                }
            }
        }
        if treads.is_empty() {
            continue;
        }

        // Contact geometry survives solver contact clustering. It also provides
        // edge support when the centre ray misses a narrow ramp or obstacle.
        let mut touched = BTreeMap::<(Entity, usize), Vec<Vec3>>::new();
        for pair in sim.contact_pairs(colliders, rigids) {
            let (Some(a), Some(b)) = (pair.collider1(), pair.collider2()) else {
                continue;
            };
            for manifold in pair.manifolds() {
                if !manifold.points().any(|c| c.dist() < 0.025) {
                    continue;
                }
                for (wheel, subshape, away) in [
                    (a, manifold.subshape1(), -manifold.normal()),
                    (b, manifold.subshape2(), manifold.normal()),
                ] {
                    let Some(body) = garage.bodies.iter().position(|e| *e == wheel) else {
                        continue;
                    };
                    let solid = garage.damage.bodies[body].solids.get(subshape as usize);
                    if let Some(solid) = solid {
                        let surfaces = touched.entry((wheel, solid.component)).or_default();
                        surfaces.push(away);
                    }
                }
            }
        }
        // Native Wheel has a separate ground sensor (507f90/507ff0), not a
        // per-frame normal-impulse threshold. Use the original `contact` mesh's
        // radial reach for a centre probe; solid cylinders retain visible sizes.
        // This keeps traction continuous as support alternates between contacts.
        let predicate =
            |e, _: &bevy_rapier3d::rapier::geometry::Collider| !garage.bodies.contains(&e);
        let filter = QueryFilter::default()
            .exclude_sensors()
            .predicate(&predicate);
        RapierQueryPipeline::new_scoped(
            &sim.broad_phase,
            colliders,
            rigids,
            &filter,
            sim.query_dispatcher(),
            |pipeline| {
                for (entity, index) in &treads {
                    let (Ok((pose, _, _)), Ok(tyres)) = (bodies.get(*entity), tyres.get(*entity))
                    else {
                        continue;
                    };
                    let tread = &tyres.0[*index];
                    if (pose.rotation * tread.axle).y.abs() > 0.4 {
                        continue;
                    }
                    if let Some((_, hit)) = pipeline.cast_ray_and_get_normal(
                        pose.transform_point(tread.center),
                        Vec3::NEG_Y,
                        tread.ground_reach,
                        true,
                    ) && hit.normal.y > 0.4
                    {
                        // The floor's own direction. A contact on a flat floor can lean by 45 degrees.
                        let surfaces = touched.entry((*entity, tread.component)).or_default();
                        surfaces.retain(|normal| normal.y <= 0.4);
                        surfaces.insert(0, hit.normal);
                    }
                }
            },
        );

        let mut standing = false;
        let mut wheels = vec![];
        let mut rolling = BTreeSet::new();
        for (entity, index) in &treads {
            let Ok(mut tyres) = tyres.get_mut(*entity) else {
                continue;
            };
            let tread = &mut tyres.0[*index];
            let surfaces = touched.remove(&(*entity, tread.component));
            let surfaces = surfaces.unwrap_or_default();
            standing |= surfaces.iter().any(|normal| normal.y > 0.4);
            tread.ground.update(&surfaces);
            let Some(ground) = tread.ground.normal() else {
                continue;
            };
            let Some((index, spec)) = rig
                .joints
                .iter()
                .enumerate()
                .find(|(_, j)| garage.bodies[j.child] == *entity)
            else {
                continue;
            };
            let (Ok(joint), Ok((pose, _, _)), Ok((parent, _, _))) = (
                joints.get(*entity),
                bodies.get(*entity),
                bodies.get(garage.bodies[spec.parent]),
            ) else {
                continue;
            };
            // Authored tyre and axle axes can differ slightly. Rotating that error with
            // the tyre would make the push precess once per wheel revolution.
            let axle = parent.rotation * joint.data.as_ref().local_basis1() * Vec3::X;
            wheels.push(Wheel {
                at: pose.transform_point(tread.center),
                axle,
                ground,
                push: garage.thrust.get(index).copied().unwrap_or(0.) * tread.grip,
                resistance: tread.resistance,
            });
            rolling.insert(*entity);
        }
        for entity in rolling {
            // On the ground the motor is off (4f582f) and contact friction rolls the wheel.
            // In the air the motor turns it from the next drive step on.
            if let Ok(mut joint) = joints.get_mut(entity) {
                joint.data.as_mut().set_motor_max_force(JointAxis::AngX, 0.);
            }
        }
        let gravity = configuration.gravity.length();
        let chassis = Chassis {
            up: chassis.rotation * Vec3::Y,
            centre: properties.center_of_mass,
            velocity,
            mass: 1. / properties.effective_inv_mass.x,
            inverse_inertia: properties.effective_world_inv_inertia,
        };
        let mut impulse = pass(&chassis, &wheels, treads.len(), gravity);
        if standing {
            impulse += steady(&velocity, &garage.damage.connected_properties(), gravity);
        }
        if let Ok(mut existing) = impulses.get_mut(root) {
            *existing += impulse;
        } else {
            commands.entity(root).insert(impulse);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: f32 = crate::STEP as f32;
    const MASS: f32 = 200.;

    fn chassis(linear: Vec3, angular: Vec3) -> Chassis {
        Chassis {
            up: Vec3::Y,
            centre: Vec3::ZERO,
            velocity: Velocity { linear, angular },
            mass: MASS,
            inverse_inertia: Mat3::from_diagonal(Vec3::splat(1. / 50.)),
        }
    }
    /// Wheels on both sides at x = 0.5 and -0.5, with a push each. Forward is -Z.
    fn wheels(right: f32, left: f32) -> [Wheel; 2] {
        [(0.5, right), (-0.5, left)].map(|(x, push)| Wheel {
            at: Vec3::X * x,
            axle: Vec3::NEG_X,
            ground: Vec3::Y,
            push,
            resistance: 0.2,
        })
    }

    #[test]
    fn thrust_matches_the_running_original() {
        // Read from the game's memory at full throttle: Red Bird, the angle motor, Z-Tek and
        // the steering unit of BEAR.
        for (force, push) in [(18., 2520.), (14., 1960.), (24., 3360.), (14., 1960.)] {
            assert_eq!(thrust(force, 1., 1., 1.), push);
            assert_eq!(thrust(force, -1., 1., 1.), -push);
        }
        // An angle motor with a scratch pushed with 1940: 99 per cent of the command.
        assert_eq!(thrust(14., 1., 1., 0.99), 1940.);
        // Damage takes at most half, a flat battery everything.
        assert_eq!(thrust(18., 1., 1., 0.), 1260.);
        assert_eq!(thrust(18., 1., 0., 1.), 0.);
        assert_eq!(thrust(18., 0.5, 1., 1.), 1260.);
    }
    #[test]
    fn each_wheel_on_the_ground_adds_its_whole_push() {
        let still = chassis(Vec3::ZERO, Vec3::ZERO);
        let one = pass(&still, &wheels(2520., 0.)[..1], 2, 12.);
        let two = pass(&still, &wheels(2520., 2520.), 2, 12.);
        assert!((one.impulse.z + 2520. * DT).abs() < 0.001, "{one:?}");
        assert!((two.impulse.z + 5040. * DT).abs() < 0.001, "{two:?}");
        assert_eq!(two.torque_impulse, Vec3::ZERO);
    }
    #[test]
    fn a_wheel_stays_grounded_for_a_fifth_of_a_second() {
        let mut ground = Ground::default();
        assert_eq!(ground.normal(), None);
        for surface in [Vec3::Y, Vec3::Z] {
            ground.update(&[surface]);
            let lost = (1..240).find(|_| {
                ground.update(&[]);
                ground.normal().is_none()
            });
            // The game's 120 steps a second.
            assert_eq!(lost, Some(24));
        }
    }
    #[test]
    fn a_wall_turns_the_push_only_when_a_second_has_passed() {
        let mut ground = Ground::default();
        // Both listeners hear of the floor, half a second apart.
        ground.update(&[Vec3::Y]);
        for _ in 1..60 {
            ground.update(&[]);
        }
        ground.update(&[Vec3::Y]);
        let mut turns = vec![];
        for step in 61..300 {
            let before = ground.normal;
            // The wheel leaves the floor for the wall and later comes back.
            ground.update(&[if step < 170 { Vec3::Z } else { Vec3::Y }]);
            if ground.normal != before {
                turns.push(step);
            }
        }
        assert!(matches!(turns[..], [120 | 121, 180 | 181]), "{turns:?}");
    }
    #[test]
    fn a_wheel_on_a_wall_pushes_up_it() {
        let [mut wheel, _] = wheels(2520., 0.);
        wheel.ground = Vec3::Z;
        let still = chassis(Vec3::ZERO, Vec3::ZERO);
        let push = pass(&still, &[wheel], 2, 12.).impulse;
        assert!((push - Vec3::Y * 2520. * DT).length() < 0.001, "{push}");
    }
    #[test]
    fn a_robot_in_the_air_only_meets_thin_air() {
        let flying = chassis(Vec3::NEG_Z * 10., Vec3::Y * 20.);
        let air = pass(&flying, &[], 4, 12.);
        assert!((air.impulse.z - 0.1 * MASS * 10. * DT).abs() < 0.001);
        assert_eq!(air.torque_impulse, Vec3::ZERO);
    }
    #[test]
    fn drag_of_one_and_a_half_times_the_chassis_sets_the_top_speed() {
        let top = 5040. / (1.5 * MASS);
        for (speed, gains) in [(top * 0.99, true), (top * 1.01, false)] {
            let moving = chassis(Vec3::NEG_Z * speed, Vec3::ZERO);
            let push = pass(&moving, &wheels(2520., 2520.), 2, 12.).impulse;
            assert_eq!(push.z < 0., gains, "at {speed} m/s: {push}");
            // It is also pressed down, by 2 kg of weight per m/s.
            assert!((push.y + 2. * speed * 12. * DT).abs() < 0.001);
        }
    }
    #[test]
    fn sideways_grip_stops_a_slide_but_not_a_turn_on_the_spot() {
        let sliding = pass(&chassis(Vec3::X * 3., Vec3::ZERO), &wheels(0., 0.), 2, 12.);
        let drag = MASS * 3. * DT;
        let grip = 0.2 * MASS * 3. * PASS;
        assert!((sliding.impulse.x + drag + grip).abs() < 0.001);
        let turning = chassis(Vec3::ZERO, Vec3::Y * 8.);
        let turned = pass(&turning, &wheels(2520., -2520.), 2, 12.);
        assert_eq!(turned.impulse, Vec3::ZERO);
        assert!((turned.torque_impulse.y - 2520. * DT).abs() < 0.001);
    }
    #[test]
    fn a_robot_on_its_back_steers_the_other_way_round() {
        // Measured with Walrus: 9.3 rad/s to the left upright, 9.1 to the right on its back.
        let mut over = chassis(Vec3::ZERO, Vec3::ZERO);
        let upright = pass(&over, &wheels(2520., -2520.), 2, 12.).torque_impulse.y;
        over.up = Vec3::NEG_Y;
        let flipped = wheels(2520., -2520.).map(|w| Wheel {
            at: w.at * Vec3::new(-1., 1., 1.),
            axle: -w.axle,
            ..w
        });
        let on_its_back = pass(&over, &flipped, 2, 12.).torque_impulse.y;
        assert!((upright - 2520. * DT).abs() < 0.001);
        assert!((on_its_back + 2520. * DT).abs() < 0.001);
    }
    #[test]
    fn the_ground_takes_spin_beyond_ten_radians_per_second() {
        let spin = |speed| {
            let turning = chassis(Vec3::ZERO, Vec3::Y * speed);
            pass(&turning, &wheels(2520., -2520.), 2, 12.)
                .torque_impulse
                .y
                / DT
        };
        // The limit sees the spin after the push of 1/60 s.
        let push = 2520. / 60. / 50.;
        assert!((spin(9.) - 2520.).abs() < 0.1);
        let excess = (2. + push) * 0.1 * MASS * 60.;
        assert!((spin(12.) - 2520. + excess).abs() < 0.1, "{}", spin(12.));
        // Without steering the wheels slow any turn, but never reverse it.
        for speed in [0.1, 5.] {
            let turning = chassis(Vec3::ZERO, Vec3::Y * speed);
            let damping = pass(&turning, &wheels(0., 0.), 2, 12.).torque_impulse.y;
            assert!(damping < 0. && speed + damping / 50. > 0.);
        }
    }
    #[test]
    fn a_turning_robot_settles_at_the_spin_of_the_original() {
        // The original's step, 60 times a second: first the push, then the limit.
        let (mut original, mut ours) = (0_f32, 0_f32);
        for _ in 0..120 {
            original += 2520. / 60. / 50.;
            original -= (original - 10.).max(0.) * 0.1 * MASS / 50.;
            for _ in 0..2 {
                let turning = chassis(Vec3::ZERO, Vec3::Y * ours);
                let wheels = wheels(2520., -2520.);
                ours += pass(&turning, &wheels, 2, 12.).torque_impulse.y / 50.;
            }
        }
        assert!((ours - original).abs() < 0.001, "{ours}, not {original}");
    }
    #[test]
    fn an_idle_robot_is_held_but_a_moving_one_hardly_slowed() {
        let robot = ReadWorldMassProperties {
            center_of_mass: Vec3::ZERO,
            effective_inv_mass: Vec3::splat(1. / 400.),
            effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(1. / 100.)),
        };
        let slowed = |speed: f32| {
            let hold = steady(&Velocity::linear(Vec3::Z * speed), &robot, 12.);
            speed + hold.impulse.z / 400.
        };
        assert!(slowed(0.001).abs() < 0.00001);
        assert!((10. - slowed(10.)) / DT < 0.25);
    }
}
