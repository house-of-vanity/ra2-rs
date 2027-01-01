//! Spin of bodies that nothing touches.
use super::{spawn::rigid, *};
use bevy::time::TimeUpdateStrategy;

/// A world without weight in which nothing touches.
fn space() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(crate::STEP),
        ))
        .insert_resource(TimestepMode::Fixed {
            dt: crate::STEP as f32,
            substeps: 1,
        })
        .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_schedule(Update));
    let mut configuration = RapierConfiguration::new(1.);
    configuration.gravity = Vec3::ZERO;
    let context = (RapierContextSimulation::default(), configuration);
    let context = app.world_mut().spawn(context).id();
    (app, context)
}
fn body(mass: f32, inertia: Vec3, spin: Vec3, context: Entity) -> impl Bundle {
    (
        rigid(RigidBody::Dynamic),
        ColliderMassProperties::MassProperties(MassProperties {
            mass,
            principal_inertia: inertia,
            ..default()
        }),
        Collider::ball(0.1),
        CollisionGroups::new(Group::NONE, Group::NONE),
        Transform::default(),
        Velocity::angular(spin),
        RapierContextEntityLink(context),
    )
}

#[test]
fn a_tumbling_part_keeps_its_spin() {
    // FlapJack's part of 10 kg. Thrown in the original's garage without drag, it kept all of
    // its spin, even about the middle axis. A real one turns over within a second.
    let inertia = Vec3::new(0.075, 0.316, 0.254);
    for spin in [Vec3::new(5., 7., 3.), Vec3::new(0.3, 0.3, 8.)] {
        let (mut app, context) = space();
        let part = app.world_mut().spawn(body(10., inertia, spin, context));
        let part = part.id();
        for _ in 0..240 {
            app.update();
        }
        let now = app.world().get::<Velocity>(part).unwrap().angular;
        assert!((now - spin).length() < 0.01, "{spin} became {now}");
    }
}
#[test]
fn a_running_disc_swings_its_tipping_robot_round_half_as_fast() {
    // The axle carries the disc's spin round with it. That takes the inertia across the axle
    // times both spins. The gyroscopic torque would double it: a disc has twice as much about
    // the axle.
    let (hull, across, disc, tip) = (40., 4., 20., 1.);
    let (mut app, context) = space();
    let spin = Vec3::X * tip;
    let hull = app
        .world_mut()
        .spawn(body(200., Vec3::splat(hull), spin, context))
        .id();
    let inertia = Vec3::new(across, 2. * across, across);
    let joint = RevoluteJointBuilder::new(Vec3::Y);
    let weapon = body(30., inertia, spin + Vec3::Y * disc, context);
    app.world_mut()
        .spawn((weapon, ImpulseJoint::new(hull, joint)));
    let seconds = 0.25;
    for _ in 0..(seconds / crate::STEP as f32) as usize {
        app.update();
    }
    let now = app.world().get::<Velocity>(hull).unwrap().angular;
    let swung = now.angle_between(spin);
    let expected = across * disc / (40. + across) * seconds;
    assert!(
        (swung / expected - 1.).abs() < 0.1,
        "{swung} rad, not {expected}"
    );
}
