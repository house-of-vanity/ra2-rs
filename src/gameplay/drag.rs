//! The drag that slows everything loose, after the original's drag action (52d2a0). It is one for
//! the whole world and gives every body the same force and torque at the same speed, whatever it
//! weighs. Heavy things hardly notice it.
use bevy::{ecs::schedule::ScheduleConfigs, ecs::system::ScheduleSystem, prelude::*};
use bevy_rapier3d::{prelude::*, rapier::dynamics::RigidBody as NativeBody};

/// Newtons for each m/s, and newton metres for each rad/s (4ac600).
const FORCE: f32 = 0.1;
const TORQUE: f32 = 0.3;

/// Speed and spin of a body after `dt` of drag. Implicit, so that even the lightest one only comes
/// to rest. The original steps ahead by what the drag is at the start.
fn slowed(body: &NativeBody, dt: f32) -> (Vec3, Vec3) {
    let mass = body.mass_properties();
    let linear = body.linvel() / (Vec3::ONE + mass.effective_inv_mass * (FORCE * dt));
    let give = |axis| mass.effective_world_inv_inertia * axis;
    let give = Mat3::from_cols(give(Vec3::X), give(Vec3::Y), give(Vec3::Z));
    let angular = (Mat3::IDENTITY + give * (TORQUE * dt)).inverse() * body.angvel();
    (linear, angular)
}

/// Runs right before a step, once everything else has given its impulses.
pub(crate) fn before_the_step() -> ScheduleConfigs<ScheduleSystem> {
    drag.after(PhysicsSet::SyncBackend)
        .before(PhysicsSet::StepSimulation)
}

/// Changes the speeds themselves. An impulse would wake its body every time, and nothing would ever
/// come to rest. The original's drag runs on sleeping bodies too, but those don't move.
fn drag(mut worlds: Query<(&RapierConfiguration, &mut RapierRigidBodySet)>) {
    for (configuration, mut world) in &mut worlds {
        // Online prediction rebuilds its contacts without moving anything.
        if !configuration.physics_pipeline_active
            || matches!(configuration.simulation_mode, SimulationMode::CollisionOnly)
        {
            continue;
        }
        let awake = |(handle, body): (_, &NativeBody)| {
            (body.is_dynamic() && !body.is_sleeping()).then_some(handle)
        };
        let awake: Vec<_> = world.bodies.iter().filter_map(awake).collect();
        for handle in awake {
            let body = &mut world.bodies[handle];
            let (linear, angular) = slowed(body, crate::STEP as f32);
            body.set_linvel(linear, false);
            body.set_angvel(angular, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::{
        dynamics::{MassProperties as NativeMass, RigidBodyBuilder},
        geometry::ColliderSet,
    };
    const DT: f32 = crate::STEP as f32;

    /// A world without weight in which nothing touches. One body for each mass and inertia, with
    /// 10 m/s and 10 rad/s about an axis of its own.
    fn loose(bodies: &[(f32, Vec3)], spin: Vec3) -> (App, Vec<Entity>) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f64(crate::STEP),
            ))
            .insert_resource(TimestepMode::Fixed {
                dt: DT,
                substeps: 1,
            })
            .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_schedule(Update))
            .add_systems(Update, before_the_step());
        let mut configuration = RapierConfiguration::new(1.);
        configuration.gravity = Vec3::ZERO;
        let context = (RapierContextSimulation::default(), configuration);
        let context = app.world_mut().spawn(context).id();
        let bodies = bodies.iter().enumerate().map(|(i, &(mass, inertia))| {
            let mass = NativeMass::new(Vec3::ZERO, mass, inertia);
            let body = (
                RigidBody::Dynamic,
                Collider::ball(0.1),
                ColliderMassProperties::MassProperties(MassProperties::from_rapier(mass)),
                Transform::from_xyz(0., 0., i as f32 * 5.),
                Velocity {
                    linear: Vec3::X * 10.,
                    angular: spin * 10.,
                },
                RapierContextEntityLink(context),
            );
            app.world_mut().spawn(body).id()
        });
        let bodies = bodies.collect();
        (app, bodies)
    }

    #[test]
    fn heavy_bodies_hardly_notice_the_drag() {
        // Ninja's throwing star, REVENGE's blade and a chassis. In the original's garage the star
        // kept 22 to 26 per cent of its spin after 1.35 s, and the blade 90.
        let masses = [18., 30., 236.].into_iter();
        let bodies: Vec<_> = masses.zip([0.29, 4.3, 74.8].map(Vec3::splat)).collect();
        let (mut app, entities) = loose(&bodies, Vec3::Y);
        let steps = (1.35 / DT) as usize;
        for _ in 0..steps {
            app.update();
        }
        for (entity, (mass, inertia)) in entities.into_iter().zip(bodies) {
            let speed = app.world().get::<Velocity>(entity).unwrap();
            let time = steps as f32 * DT;
            for (left, rate) in [
                (speed.linear.x / 10., 0.1 / mass),
                (speed.angular.y / 10., 0.3 / inertia.y),
            ] {
                let expected = (-rate * time).exp();
                assert!((left - expected).abs() < 0.002, "{left}, not {expected}");
            }
        }
    }
    #[test]
    fn the_drag_never_turns_a_body_round() {
        // From 100 kg down to a millionth of a gram, round, flat and lopsided.
        for power in -9..3 {
            let size = 10_f32.powi(power);
            for shape in [Vec3::ONE, Vec3::new(1., 0.001, 1.), Vec3::new(1., 0.5, 0.6)] {
                for axis in [Vec3::X, Vec3::Y, Vec3::ONE.normalize()] {
                    let mass = NativeMass::new(Vec3::ZERO, size, shape * size);
                    let mut body = RigidBodyBuilder::dynamic()
                        .additional_mass_properties(mass)
                        .rotation(Vec3::new(0.3, -1.1, 0.7))
                        .linvel(axis * 10.)
                        .angvel(axis * 10.)
                        .build();
                    body.recompute_mass_properties_from_colliders(&ColliderSet::new());
                    let (linear, angular) = slowed(&body, DT);
                    for (after, before) in [(linear, body.linvel()), (angular, body.angvel())] {
                        assert!(after.is_finite());
                        assert!(after.dot(before) >= 0. && after != before);
                        assert!(after.length() < before.length(), "{size} kg: {after}");
                    }
                }
            }
        }
    }
    #[test]
    fn rebuilding_contacts_slows_nothing() {
        let (mut app, entities) = loose(&[(1., Vec3::splat(0.01))], Vec3::Y);
        app.update();
        let speed = |app: &App| *app.world().get::<Velocity>(entities[0]).unwrap();
        let before = speed(&app);
        let switch = |app: &mut App, mode| {
            let mut worlds = app.world_mut().query::<&mut RapierConfiguration>();
            for mut configuration in worlds.iter_mut(app.world_mut()) {
                configuration.simulation_mode = mode;
            }
            app.update();
        };
        switch(&mut app, SimulationMode::CollisionOnly);
        assert_eq!(speed(&app), before);
        switch(&mut app, SimulationMode::Full);
        assert!(speed(&app).linear.x < before.linear.x);
    }
    #[test]
    fn a_body_falls_asleep_with_the_drag_and_stays_asleep() {
        let (mut app, entities) = loose(&[(1., Vec3::splat(0.01))], Vec3::Y);
        let body = entities[0];
        app.world_mut().entity_mut(body).insert(Sleeping::default());
        *app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::linear(Vec3::X * 0.01);
        let asleep = |app: &App| app.world().get::<Sleeping>(body).unwrap().sleeping;
        for _ in 0..480 {
            app.update();
        }
        assert!(asleep(&app));
        let place = *app.world().get::<Transform>(body).unwrap();
        for _ in 0..240 {
            app.update();
            assert!(asleep(&app));
        }
        assert_eq!(*app.world().get::<Transform>(body).unwrap(), place);
    }
}
