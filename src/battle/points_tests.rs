//! Who scores for a hit, from the contact to the score.
use super::*;
use crate::gameplay::{
    RobotOwner,
    damage::{BodyParts, Solid, capture, contacts},
};
use arena_core::health::PartHealth;
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

/// Two boxes of 100 kg meet, after the 0.6 s in which nothing takes damage. A third is far away.
/// Returns the points of both and the HP that both lost.
fn meet(speeds: [f32; 2], mode: Mode, change: impl Fn(&mut App)) -> ([f32; 2], [f32; 2]) {
    let interval = Duration::from_secs_f64(crate::STEP);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin))
        .insert_resource(Time::<Fixed>::from_duration(interval))
        .insert_resource(TimeUpdateStrategy::ManualDuration(interval))
        .insert_resource(TimestepMode::Fixed {
            dt: crate::STEP as f32,
            substeps: 1,
        })
        .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_fixed_schedule())
        .init_resource::<Assets<Mesh>>()
        .insert_resource(crate::garage::Garage::simulation(RobotInstance::new(
            0,
            Entity::PLACEHOLDER,
            default(),
        )))
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        });
    let mut physics = RapierConfiguration::new(1.);
    physics.gravity = Vec3::ZERO;
    let context = app
        .world_mut()
        .spawn((RapierContextSimulation::default(), physics))
        .id();
    let mut document = arena_core::editor::Workshop::new().robot;
    document.components.truncate(1);
    document.components.push(document.components[0].clone());
    document.components[1].class = "ControlBoard".into();
    let mut session = Session {
        phase: Phase::Playing,
        mode,
        ..default()
    };
    for (i, speed) in [speeds[0], speeds[1], 0.].into_iter().enumerate() {
        let collider = Collider::cuboid(0.5, 0.5, 0.5);
        let body = app.world_mut().spawn((
            RobotBody,
            RobotOwner(i as u32 + 1),
            RigidBody::Dynamic,
            collider.clone(),
            ColliderMassProperties::Mass(100.),
            Transform::from_xyz([0., 7., 50.][i], 0., 0.),
            Velocity::linear(Vec3::X * speed),
            ReadWorldMassProperties::default(),
            ReadMassProperties::default(),
            RapierContextEntityLink(context),
        ));
        let mut robot = RobotInstance::new(i as u32 + 1, context, default());
        robot.bodies = vec![body.id()];
        robot.document = Some(document.clone());
        robot.active = true;
        robot.running = true;
        robot.damage.health.parts = vec![PartHealth::new(1_000., true); 2];
        robot.damage.bodies = vec![BodyParts {
            solids: vec![Solid {
                component: 0,
                tool: false,
                profile: default(),
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                collider,
            }],
            masses: vec![(0, 100.)],
            ..default()
        }];
        session.robots.push(robot);
    }
    app.insert_resource(session)
        .add_systems(FixedUpdate, capture.before(PhysicsSet::SyncBackend))
        .add_systems(
            FixedUpdate,
            (contacts, step).chain().after(PhysicsSet::Writeback),
        );
    change(&mut app);
    for _ in 0..180 {
        app.update();
    }
    let session = app.world().resource::<Session>();
    let lost = [0, 1].map(|i| session.robots[i].damage.health.received);
    ([session.score[0], session.score[1]], lost)
}
fn robot(app: &mut App, index: usize) -> Mut<'_, RobotInstance> {
    let session = app.world_mut().resource_mut::<Session>();
    session.map_unchanged(|s| &mut s.robots[index])
}

#[test]
fn a_robot_that_stands_still_scores_too() {
    // In the original, a robot with its driver off gets every point of the damage that its
    // attackers take on it.
    for speeds in [[8., 0.], [0., -8.], [4., -4.]] {
        let (points, lost) = meet(speeds, Mode::Deathmatch, |_| ());
        assert!(lost.iter().all(|hp| *hp > 1.), "{lost:?}");
        assert_eq!(points, [lost[1].floor(), lost[0].floor()], "{speeds:?}");
    }
}
#[test]
fn partners_and_the_hill_give_no_points() {
    for mode in [Mode::Teams, Mode::KingOfHill] {
        let (points, lost) = meet([8., 0.], mode, |_| ());
        assert!(lost.iter().all(|hp| *hp > 1.), "{lost:?}");
        assert_eq!(points, [0.; 2]);
    }
}
#[test]
fn a_robot_that_is_out_gives_no_points_but_still_scores() {
    // The third robot keeps the match going.
    let (points, lost) = meet([8., 0.], Mode::BattleRoyal, |app| {
        app.world_mut().resource_mut::<Session>().eliminated[1] = true;
        // It takes no more damage from contacts, so one hit goes straight to the score.
        let attacker = robot(app, 0).bodies[0];
        let mut out = robot(app, 1);
        out.damage.impacts.push((attacker, 0, 20., Vec3::ZERO));
    });
    assert!(lost[0] > 1. && lost[1] == 0., "{lost:?}");
    assert_eq!(points, [0., lost[0].floor()]);
}
#[test]
fn a_part_gives_what_it_had_left_and_the_chassis_the_whole_hit() {
    let whole = meet([8., 0.], Mode::Deathmatch, |_| ()).0[0];
    for (component, points) in [(0, whole), (1, 5.)] {
        let result = meet([8., 0.], Mode::Deathmatch, |app| {
            let mut victim = robot(app, 1);
            victim.damage.bodies[0].solids[0].component = component;
            victim.damage.health.parts[component].current = 5.;
        });
        assert_eq!((result.0[0], result.1[1]), (points, 5.));
    }
}
#[test]
fn a_loose_part_gives_no_points() {
    let (points, lost) = meet([8., 0.], Mode::Deathmatch, |app| {
        // Its robot is elsewhere, but the part keeps its owner.
        let elsewhere = app
            .world_mut()
            .spawn((RobotBody, Transform::default()))
            .id();
        robot(app, 0).bodies = vec![elsewhere];
    });
    assert!(lost[1] > 1., "{lost:?}");
    assert_eq!(points, [0.; 2]);
}
