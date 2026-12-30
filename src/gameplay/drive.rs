//! Fixed-step actuation, electricity and pneumatic budgets. No edits to the workshop robot.
use super::*;
#[derive(Component)]
pub(crate) struct Motor(pub usize);
pub(crate) fn motors(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    mut joints: Query<(Entity, &Motor, &mut ImpulseJoint)>,
    poses: Query<&Transform, With<RobotBody>>,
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
    poses: &Query<&Transform, With<RobotBody>>,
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
    let mut electric_rated = 0.;
    let mut air_capacity = 0.;
    let mut air_rate = 0.;
    for s in damage
        .supplies
        .iter()
        .filter(|s| damage.health.operational(s.component))
    {
        electric_capacity += s.electricity;
        electric_rated += s.electric_rate;
        // A damaged battery gives less (4b40a0), down to half.
        let health = damage.health.parts[s.component].fraction();
        electric_rate += s.electric_rate * (0.5 + 0.5 * health);
        air_capacity += s.air;
        air_rate += s.air_rate;
    }
    rig.electrical.capacity = electric_capacity;
    rig.electrical.max_rate = electric_rate;
    rig.electrical.rated = electric_rated;
    rig.electrical.remaining = rig.electrical.remaining.min(electric_capacity);
    rig.pneumatic.capacity = air_capacity;
    rig.pneumatic.max_rate = air_rate;
    rig.pneumatic.remaining = rig.pneumatic.remaining.min(air_capacity);
    let mut measured = vec![None; rig.joints.len()];
    for (_, Motor(i), joint) in joints.iter().filter(|(e, _, _)| bodies.contains(e)) {
        let spec = &rig.joints[*i];
        if let Ok([parent, child]) = poses.get_many([bodies[spec.parent], bodies[spec.child]]) {
            measured[*i] = Some(joint_position(
                parent,
                child,
                joint.data.as_ref(),
                matches!(spec.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston),
            ));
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
        .zip(states.iter())
        .map(|((j, t), state)| match j.kind {
            // Not for steering alone.
            ActuatorKind::Spin if t.2 > 0. => {
                j.electricity * commands.get(j.component).map_or(0., |c| c.drive.abs())
            }
            ActuatorKind::Burst if !state.takes_power(j) => 0.,
            _ => j.electricity * t.2,
        })
        .sum();
    let air: f32 = rig
        .joints
        .iter()
        .zip(&targets)
        .map(|(j, t)| j.air * t.2)
        .sum();
    let e = rig.electrical.power(electric, dt);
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
        } else if spec.kind == ActuatorKind::Servo {
            // Takes power, but turns as fast with an empty battery as with a full one (4ed3c0).
            1.0
        } else {
            (if spec.electricity > 0.0 { e } else { 1.0 }) * (if spec.air > 0.0 { a } else { 1.0 })
        };
        if spec.kind == ActuatorKind::Spin {
            let drive = commands.get(spec.component).map_or(0., |c| c.drive);
            thrust[*i] = tyres::thrust(spec.force, drive, supply, fraction);
        }
        let data = joint.data.as_mut();
        let burst = matches!(spec.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston);
        if burst {
            let target = position.unwrap_or(spec.start);
            let error = target - measured[*i].unwrap_or(spec.start);
            let striking = states[*i].burst_time > 0. && !states[*i].returning;
            // Weak batteries take speed and force from a stroke (4468bc).
            let power = if spec.kind == ActuatorKind::Burst {
                supply
            } else {
                1.
            };
            let speed = velocity.abs()
                * power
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
            // Weak batteries take speed from a motor (4f59f9), not torque.
            data.set_motor_velocity(axis, velocity * supply, tuning.motor_damping);
        }
        let supply = match spec.kind {
            ActuatorKind::Spin => f32::from(supply > 0.),
            _ => supply,
        };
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
