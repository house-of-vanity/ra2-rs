//! Fixed-step actuation, electricity and pneumatic budgets. No edits to the workshop robot.
use super::*;
#[derive(Component)]
pub(crate) struct Motor(pub usize);
type Pose = (
    &'static Transform,
    &'static Velocity,
    &'static ReadWorldMassProperties,
);
/// A limit of Rapier, not of the original, which has none. Rapier turns a body by at
/// most π/4 per step, 94 rad/s here. The rest is room for the robot's own turns.
const MAX_SPIN: f32 = 90.;
/// Lets a motor reach the speed it is given within one step, if its torque allows.
const RIGID: f32 = 1e5;
pub(crate) fn motors(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    mut joints: Query<(Entity, &Motor, &mut ImpulseJoint)>,
    poses: Query<Pose, With<RobotBody>>,
) {
    let client = battle.as_ref().is_some_and(|s| s.network && !s.authority);
    for garage in instances_mut(&mut host, battle.as_deref_mut())
        .filter(|r| r.active && !(client && r.id > 0))
    {
        motors_for(garage, &mut joints, &poses);
    }
}
pub(crate) fn motors_for(
    garage: &mut RobotInstance,
    joints: &mut Query<(Entity, &Motor, &mut ImpulseJoint)>,
    poses: &Query<Pose, With<RobotBody>>,
) {
    let RobotInstance {
        tuning,
        bodies,
        rig,
        states,
        thrust,
        commands,
        damage,
        document,
        ..
    } = garage;
    let Some(rig) = rig else {
        return;
    };
    let dt = crate::STEP as f32;
    let mut electric_capacity = 0.;
    let mut electric_rate = 0.;
    let mut air_capacity = 0.;
    let mut air_rate = 0.;
    for s in damage
        .supplies
        .iter()
        .filter(|s| damage.health.operational(s.component))
    {
        electric_capacity += s.electricity;
        electric_rate += s.electric_rate;
        air_capacity += s.air;
        air_rate += s.air_rate;
    }
    rig.electrical.capacity = electric_capacity;
    rig.electrical.max_rate = electric_rate;
    rig.electrical.remaining = rig.electrical.remaining.min(electric_capacity);
    rig.pneumatic.capacity = air_capacity;
    rig.pneumatic.max_rate = air_rate;
    rig.pneumatic.remaining = rig.pneumatic.remaining.min(air_capacity);
    let mut measured = vec![None; rig.joints.len()];
    let mut hinges = vec![None; rig.joints.len()];
    for (_, Motor(i), joint) in joints.iter().filter(|(e, _, _)| bodies.contains(e)) {
        let spec = &rig.joints[*i];
        if let Ok([parent, child]) = poses.get_many([bodies[spec.parent], bodies[spec.child]]) {
            let position = joint_position(
                parent.0,
                child.0,
                joint.data.as_ref(),
                matches!(spec.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston),
            );
            measured[*i] = Some(position);
            let axle = parent.0.rotation * joint.data.as_ref().local_basis1() * Vec3::X;
            let inverse =
                parent.2.effective_world_inv_inertia + child.2.effective_world_inv_inertia;
            hinges[*i] = Some(Hinge {
                angle: position,
                speed: (child.1.angular - parent.1.angular).dot(axle),
                inertia: axle.dot(inverse * axle).max(1e-6).recip(),
            });
        }
    }
    let board_alive = document.as_ref().is_some_and(|robot| {
        robot
            .components
            .iter()
            .enumerate()
            .any(|(i, c)| c.class == "ControlBoard" && damage.health.operational(i))
    });
    let has_control =
        garage.running && rig.control_board && board_alive && damage.health.operational(0);
    let targets = rig
        .joints
        .iter()
        .enumerate()
        .map(|(i, j)| {
            if !has_control
                || !damage.health.operational(j.component)
                || (j.kind == ActuatorKind::Burst
                    && damage.health.parts[j.component].fraction() <= 0.5)
            {
                return (None, 0., 0.);
            }
            states[i].step(
                j,
                commands.get(j.component).copied().unwrap_or_default(),
                dt,
                measured[i],
            )
        })
        .collect::<Vec<_>>();
    let electric: f32 = rig
        .joints
        .iter()
        .zip(&targets)
        .map(|(j, t)| j.electricity * t.2)
        .sum();
    let air: f32 = rig
        .joints
        .iter()
        .zip(&targets)
        .map(|(j, t)| j.air * t.2)
        .sum();
    let e = if electric > 0. && rig.electrical.max_rate <= 0. {
        0.
    } else if electric > 0.0 {
        rig.electrical
            .consume(electric.min(rig.electrical.max_rate), dt)
    } else {
        f32::from(rig.electrical.remaining > 0.0 && rig.electrical.max_rate > 0.0)
    };
    let a = if air > 0. && rig.pneumatic.max_rate <= 0. {
        0.
    } else if air > 0.0 {
        rig.pneumatic.consume(air.min(rig.pneumatic.max_rate), dt)
    } else {
        f32::from(rig.pneumatic.remaining > 0.0 && rig.pneumatic.max_rate > 0.0)
    };
    for command in commands.iter_mut() {
        command.fire = false;
    }
    thrust.clear();
    thrust.resize(rig.joints.len(), 0.);
    for (_, Motor(i), mut joint) in joints.iter_mut().filter(|(e, _, _)| bodies.contains(e)) {
        let spec = &rig.joints[*i];
        let (position, velocity, activity) = targets[*i];
        let linear = matches!(spec.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston);
        let axis = if linear {
            JointAxis::LinX
        } else {
            JointAxis::AngX
        };
        let health = damage.health.parts.get(spec.component);
        let fraction = health.map_or(0., |p| p.fraction());
        let enabled = damage.health.operational(0)
            && health.is_some_and(|p| p.alive())
            && !(spec.kind == ActuatorKind::Burst && fraction <= 0.5);
        let supply = if !has_control || !enabled {
            0.0
        } else {
            (if spec.electricity > 0.0 { e } else { 1.0 }) * (if spec.air > 0.0 { a } else { 1.0 })
        };
        if spec.kind == ActuatorKind::Spin {
            let drive = commands.get(spec.component).map_or(0., |c| c.drive);
            thrust[*i] = tyres::thrust(spec.force, drive, supply, fraction);
        }
        let data = joint.data.as_mut();
        // A wheel is so light that it is at full speed at once, with this motor or without.
        if spec.kind == ActuatorKind::Spin && damage.bodies[spec.child].wheels.is_empty() {
            let drive = commands.get(spec.component).map_or(0., |c| c.drive);
            let torque = spec.rating()[1] * supply * (0.5 + 0.5 * fraction);
            let target = spec.spin_target(drive).filter(|_| torque > 0.);
            let (speed, force) = target.zip(hinges[*i]).map_or((0., 0.), |(target, hinge)| {
                let impulse = states[*i].chase(target, torque, MAX_SPIN, hinge);
                (hinge.speed + impulse / hinge.inertia, impulse.abs() / dt)
            });
            data.set_motor_velocity(axis, speed, RIGID);
            data.set_motor_max_force(axis, force);
            continue;
        }
        let burst = matches!(spec.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston);
        if burst {
            let target = position.unwrap_or(spec.start);
            let error = target - measured[*i].unwrap_or(spec.start);
            let striking = states[*i].burst_time > 0. && !states[*i].returning;
            let speed = velocity.abs()
                * if striking {
                    tuning.strike_speed_scale
                } else {
                    1.
                };
            // Native velocity motor with a torque cap, fast stroke and slower return.
            data.set_motor_velocity(
                axis,
                (error * if striking { 60. } else { 20. }).clamp(-speed, speed),
                tuning.motor_damping * if striking { 1.5 } else { 1. },
            );
            if let Some(limits) = spec.limits {
                data.set_limits(
                    axis,
                    if states[*i].burst_time <= 0. && error.abs() < 0.05 {
                        [spec.start, spec.start]
                    } else {
                        limits
                    },
                );
            }
        } else if let Some(position) = position {
            data.set_motor_position(axis, position, tuning.servo_stiffness, tuning.servo_damping);
        } else {
            data.set_motor_velocity(axis, velocity, tuning.motor_damping);
        }
        let native_torque = if burst && !states[*i].returning && activity > 0. {
            spec.burst_force * tuning.strike_force_scale
        } else {
            spec.force
        };
        let torque = native_torque * tuning.motor_force_scale;
        data.set_motor_max_force(
            axis,
            if spec.kind == ActuatorKind::Passive {
                0.
            } else {
                torque
                    * supply
                    * (0.5 + 0.5 * fraction)
                    * if position.is_some() { 1. } else { activity }
            },
        );
    }
}

/// Feedback uses the same local frames as the solver, so a nonidentity rest
/// orientation measures zero. Comparing raw body quaternions loses that offset.
pub(crate) fn joint_position(
    parent: &Transform,
    child: &Transform,
    joint: &GenericJoint,
    linear: bool,
) -> f32 {
    let frame = parent.rotation * joint.local_basis1();
    if linear {
        return (child.transform_point(joint.local_anchor2())
            - parent.transform_point(joint.local_anchor1()))
        .dot(frame * Vec3::X);
    }
    let relative = (frame.inverse() * child.rotation * joint.local_basis2()).normalize();
    let angle = 2.0 * relative.x.atan2(relative.w);
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::garage::Garage;
    use arena_core::{JointKind, health::PartHealth, robot::RobotComponent};

    /// Speed of an upright disc on a hull that cannot move, 60 times a second, with its motor
    /// at full power and `energy` in the battery.
    fn disc(power: [f32; 2], mass: f32, inertia: f32, energy: f32, wheel: bool) -> Vec<f32> {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(crate::STEP),
            ))
            .insert_resource(TimestepMode::Fixed {
                dt: crate::STEP as f32,
                substeps: 1,
            })
            .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_schedule(Update))
            .add_systems(Update, motors.before(PhysicsSet::SyncBackend));
        let world = app.world_mut();
        let mut configuration = RapierConfiguration::new(1.);
        configuration.gravity = Vec3::ZERO;
        let context = world
            .spawn((RapierContextSimulation::default(), configuration))
            .id();
        let [hull, disc] = [RigidBody::Fixed, RigidBody::Dynamic].map(|kind| {
            world
                .spawn((
                    RobotBody,
                    kind,
                    Transform::default(),
                    Velocity::zero(),
                    ReadWorldMassProperties::default(),
                    RapierContextEntityLink(context),
                ))
                .id()
        });
        let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
            .local_basis1(Quat::from_rotation_arc(Vec3::X, Vec3::Y))
            .local_basis2(Quat::from_rotation_arc(Vec3::X, Vec3::Y))
            .build();
        joint.set_motor_model(JointAxis::AngX, MotorModel::AccelerationBased);
        world.entity_mut(disc).insert((
            AdditionalMassProperties::MassProperties(MassProperties {
                mass,
                principal_inertia: Vec3::splat(inertia),
                ..default()
            }),
            Motor(0),
            ImpulseJoint::new(hull, joint),
        ));

        let config = crate::config::GarageConfig::default();
        let mut robot = RobotInstance::new(1, context, config);
        let mut document = arena_core::editor::Workshop::new().robot;
        document.components = ["Chassis", "ControlBoard", "SpinMotor", "Battery"]
            .map(|class| RobotComponent {
                parent: Some(0),
                parent_mount: 0,
                own_mount: 0,
                mounting: default(),
                class: class.into(),
                definition: String::new(),
                settings: default(),
            })
            .into();
        robot.damage.health.parts = vec![PartHealth::new(100., true); 4];
        robot.damage.supplies = vec![damage::Supply {
            component: 3,
            electricity: 1e6,
            electric_rate: 400.,
            air: 0.,
            air_rate: 0.,
        }];
        robot.damage.bodies = vec![default(); 2];
        if wheel {
            robot.damage.bodies[1].wheels = vec![(2, 0.3)];
        }
        let mut rig = Rig {
            control_board: true,
            ..default()
        };
        rig.electrical.remaining = energy;
        rig.joints = vec![RigJoint {
            component: 2,
            parent: 0,
            child: 1,
            anchor: Vec3::ZERO,
            axis: Vec3::Y,
            child_rotation: Quat::IDENTITY,
            kind: ActuatorKind::Spin,
            motion: JointKind::Hinge {
                limited: false,
                limits: [0.; 2],
                friction: 0.,
            },
            limits: None,
            speed: power[0],
            return_speed: 0.,
            force: power[1],
            load: [mass, 0.],
            burst_force: 0.,
            electricity: 200.,
            air: 0.,
            start: 0.,
            stop: 0.,
        }];
        robot.bodies = vec![hull, disc];
        robot.states = vec![default()];
        robot.commands = vec![default(); 4];
        robot.commands[2].drive = 1.;
        robot.document = Some(document);
        robot.rig = Some(rig);
        (robot.active, robot.running) = (true, true);
        app.insert_resource(Garage::simulation(robot));
        app.finish();
        app.cleanup();
        (0..720)
            .map(|_| {
                app.update();
                app.update();
                app.world().get::<Velocity>(disc).unwrap().angular.y
            })
            .collect()
    }
    fn settled(speeds: &[f32]) -> f32 {
        let end = &speeds[300..];
        end.iter().sum::<f32>() / end.len() as f32
    }

    #[test]
    fn a_heavy_weapon_stays_well_below_the_target_of_its_motor() {
        // Berserker's bar and Ripblade's blade on a Z-Tek motor, which would aim at 23 and 32.
        // Inertia from how fast the original speeds them up. There they keep 59 and 55 %.
        for (mass, inertia, target) in [(72., 50., 23.), (53., 17.7, 32.)] {
            let share = settled(&disc([36., 24.], mass, inertia, 1e6, false)) / target;
            assert!((0.5..0.65).contains(&share), "{share:.2}");
        }
        // Coal Miner's drum is easy to turn, but its 45 kg lower the target from 18 to 11.
        let speed = settled(&disc([18., 14.], 45., 1.75, 1e6, false));
        assert!((speed - 11.).abs() < 0.5, "{speed:.1}");
    }
    #[test]
    fn a_weapon_stands_still_without_power() {
        assert_eq!(settled(&disc([36., 24.], 72., 50., 0., false)), 0.);
    }
    #[test]
    fn wheels_keep_their_own_motor() {
        let speed = settled(&disc([36., 24.], 72., 50., 1e6, true));
        assert!((speed - 36.).abs() < 0.5, "{speed:.1}");
    }
    #[test]
    fn feedback_is_relative_to_the_joint_rest_frames() {
        let parent = Transform::from_rotation(Quat::from_rotation_y(0.7));
        let rest = Quat::from_rotation_z(-1.3) * Quat::from_rotation_x(2.1);
        let world = Quat::from_rotation_y(-0.4);
        let joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
            .local_basis1(parent.rotation.inverse() * world)
            .local_basis2(rest.inverse() * world)
            .build();
        for angle in [0.0, -2.4, 2.4] {
            let child =
                Transform::from_rotation(Quat::from_axis_angle(world * Vec3::X, angle) * rest);
            assert!((joint_position(&parent, &child, &joint, false) - angle).abs() < 0.00001);
        }
    }
}
