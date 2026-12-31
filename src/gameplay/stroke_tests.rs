//! Strokes of the burst weapons, from the press to the moment the weapon is ready again.
use super::*;
use arena_core::{JointKind, health::PartHealth, mechanism::RigJoint};
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

struct Step {
    /// How far the weapon is out, and how fast the chassis moves.
    out: f32,
    chassis: f32,
    block: f32,
    busy: bool,
}
/// A weapon on a floating chassis of 200 kg fires once.
struct Shot {
    kind: ActuatorKind,
    stop: f32,
    /// Mass of the weapon.
    mass: f32,
    /// Torque that turns the arm outwards.
    load: f32,
    /// Speed of the whole robot.
    speed: f32,
    /// Distance from the weapon to a block of 500 kg in its way.
    block: Option<f32>,
}
const ARM: Shot = Shot {
    kind: ActuatorKind::Burst,
    stop: 1.6,
    mass: 25.,
    load: 0.,
    speed: 0.,
    block: None,
};
const PISTON: Shot = Shot {
    kind: ActuatorKind::BurstPiston,
    stop: 0.73,
    ..ARM
};
fn fire(shot: Shot) -> Vec<Step> {
    let Shot { kind, stop, .. } = shot;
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
        .add_systems(FixedUpdate, drive::motors.before(PhysicsSet::SyncBackend));
    let mut physics = RapierConfiguration::new(1.);
    physics.gravity = Vec3::ZERO;
    let context = app
        .world_mut()
        .spawn((RapierContextSimulation::default(), physics))
        .id();
    let linear = kind == ActuatorKind::BurstPiston;
    let mut body = |mass: f32, size: Vec3| {
        let size = size / 2.;
        app.world_mut()
            .spawn((
                RobotBody,
                RigidBody::Dynamic,
                Collider::cuboid(size.x, size.y, size.z),
                ColliderMassProperties::Mass(mass),
                Transform::default(),
                Velocity::linear(Vec3::X * shot.speed),
                ReadWorldMassProperties::default(),
                RapierContextEntityLink(context),
            ))
            .id()
    };
    let bodies = [
        body(200., Vec3::new(1.5, 0.5, 1.5)),
        body(shot.mass, Vec3::new(0.2, 0.2, 1.)),
        body(500., Vec3::ONE),
    ];
    // Out of the way, unless the weapon shall hit it.
    let near = shot
        .block
        .map_or(Vec3::Y * 50., |gap| Vec3::X * (0.1 + gap + 0.5));
    *app.world_mut().get_mut::<Transform>(bodies[2]).unwrap() = Transform::from_translation(near);
    app.world_mut()
        .entity_mut(bodies[0])
        .insert(CollisionGroups::new(Group::GROUP_2, Group::NONE));
    let locked = if linear {
        JointAxesMask::LOCKED_PRISMATIC_AXES
    } else {
        JointAxesMask::LOCKED_REVOLUTE_AXES
    };
    let mut joint = GenericJointBuilder::new(locked)
        .local_axis1(Vec3::X)
        .local_axis2(Vec3::X)
        .build();
    joint.set_contacts_enabled(false);
    app.world_mut().entity_mut(bodies[1]).insert((
        ImpulseJoint::new(bodies[0], joint),
        drive::Motor(0),
        ExternalForce {
            torque: Vec3::X * shot.load,
            ..default()
        },
    ));
    let (power, burst) = if linear {
        ([60., 100.], [60., 100.])
    } else {
        ([5., 35.], [50., 90.])
    };
    let mut document = arena_core::editor::Workshop::new().robot;
    document.components.truncate(1);
    document
        .components
        .resize(3, document.components[0].clone());
    document.components[2].class = "ControlBoard".into();
    let mut robot = RobotInstance::new(1, context, default());
    robot.rig = Some(Rig {
        joints: vec![RigJoint {
            component: 1,
            parent: 0,
            child: 1,
            anchor: Vec3::ZERO,
            axis: Vec3::X,
            child_rotation: Quat::IDENTITY,
            kind,
            motion: JointKind::Slider { limits: [0., stop] },
            // Wider than the stroke, as in many part files.
            limits: Some([-0.2, stop + 0.2]),
            speed: burst[0],
            return_speed: power[0],
            force: power[1],
            burst_force: burst[1],
            electricity: 0.,
            air: 0.,
            start: 0.,
            stop,
        }],
        control_board: true,
        ..default()
    });
    robot.bodies = bodies[..2].to_vec();
    robot.document = Some(document);
    robot.states = vec![default()];
    robot.commands = vec![default(); 3];
    robot.damage.health.parts = vec![PartHealth::new(1_000., true); 3];
    robot.active = true;
    robot.running = true;
    app.insert_resource(crate::garage::Garage::simulation(robot));
    for _ in 0..10 {
        app.update();
    }
    app.world_mut()
        .resource_mut::<crate::garage::Garage>()
        .commands[1]
        .fire = true;
    let mut steps = vec![];
    for _ in 0..240 {
        app.update();
        let at = |i: usize| app.world().get::<Transform>(bodies[i]).unwrap();
        let joint = app.world().get::<ImpulseJoint>(bodies[1]).unwrap();
        let robot = app.world().resource::<crate::garage::Garage>();
        steps.push(Step {
            out: drive::joint_position(at(0), at(1), joint.data.as_ref(), linear),
            chassis: app.world().get::<Velocity>(bodies[0]).unwrap().linear.x,
            block: app.world().get::<Velocity>(bodies[2]).unwrap().linear.x,
            busy: robot.states[0].burst_time > 0.,
        });
    }
    steps
}
fn seconds(steps: usize) -> f32 {
    steps as f32 * crate::STEP as f32
}

#[test]
fn an_arm_waits_at_its_stop_and_returns_at_a_constant_speed() {
    let steps = fire(ARM);
    let there = steps.iter().position(|s| s.out > 1.55).unwrap();
    assert!(seconds(there) < 0.25, "{there}");
    let at = |time: f32| steps[(time / crate::STEP as f32) as usize].out;
    assert!((at(0.58) - 1.6).abs() < 0.05, "{}", at(0.58));
    // 5 rad/s in the part's file are 4 in the original.
    let speed = (at(0.7) - at(0.9)) / 0.2;
    assert!((speed - 4.).abs() < 0.05, "{speed}");
    let ready = seconds(steps.iter().position(|s| !s.busy).unwrap());
    assert!((0.98..1.08).contains(&ready), "{ready}");
    assert!(steps.last().unwrap().out.abs() < 0.05);
}
#[test]
fn an_arm_comes_home_against_a_load() {
    // Its motor has 1400 N m for the way back.
    let ready = |load| {
        let steps = fire(Shot { load, ..ARM });
        steps.iter().position(|s| !s.busy).map(seconds)
    };
    let loaded = ready(1_200.).expect("home against 1200 N m");
    assert!((0.98..1.1).contains(&loaded), "{loaded}");
    assert_eq!(ready(1_600.), None);
}
#[test]
fn an_arm_strikes_and_waits_against_a_load() {
    // Its motor has 3600 N m for the strike, and then a lock.
    let furthest = |load, from: f32, to: f32| {
        let steps = fire(Shot { load, ..ARM });
        let at = |time: f32| (time / crate::STEP as f32) as usize;
        let seen = steps[at(from)..at(to)].iter().map(|s| s.out);
        (seen.clone().fold(9., f32::min), seen.fold(0., f32::max))
    };
    assert!(furthest(-3_000., 0.4, 0.58).0 > 1.5);
    assert!(furthest(-4_000., 0., 0.58).1 < 0.1);
}
#[test]
fn an_arm_that_stops_dead_slows_a_moving_robot() {
    // 25 of 225 kg lose their speed at the stop and again at home.
    let steps = fire(Shot { speed: 5., ..ARM });
    let last = steps.last().unwrap().chassis;
    let share: f32 = 200. / 225.;
    assert!((last - 5. * share * share).abs() < 0.05, "{last}");
}
#[test]
fn a_piston_only_moves_the_chassis_when_it_stops() {
    // 15 kg is the lightest shaft of a stock robot, and the fastest.
    for (stop, mass) in [(0.9, 25.), (0.73, 25.), (0.5, 25.), (0.73, 15.), (0.6, 15.)] {
        let steps = fire(Shot {
            stop,
            mass,
            ..PISTON
        });
        let there = steps.iter().position(|s| s.out > stop - 0.01).unwrap();
        assert!(steps[..there - 1].iter().all(|s| s.chassis.abs() < 0.01));
        // 10 kN until 0.05 m before the end, then both together.
        let speed = (20_000. / mass * (stop - 0.05)).sqrt() * mass / (200. + mass);
        let chassis = steps[there + 3].chassis;
        assert!((chassis - speed).abs() < 0.2, "{stop}: {chassis}, {speed}");
        let furthest = steps.iter().fold(0_f32, |a, s| a.max(s.out));
        assert!(
            (furthest - stop).abs() < 0.05,
            "{stop}, {mass} kg: {furthest}"
        );
        // 0.25 s in the original's steps of 1/30 s, of which the first goes to the press.
        let back = seconds(steps.iter().rposition(|s| s.out > stop - 0.03).unwrap());
        assert!((0.22..0.26).contains(&back), "{stop}: {back}");
        let ready = seconds(steps.iter().position(|s| !s.busy).unwrap());
        assert!((0.28..0.36).contains(&ready), "{stop}: {ready}");
        assert!(steps.last().unwrap().out.abs() < 0.05);
    }
}
#[test]
fn a_shaft_stops_against_the_chassis_at_home_too() {
    // It takes back the speed it gave, also if a look finds it just before it is home.
    for step in 0..24 {
        let stop = 0.5 + 0.02 * step as f32;
        let steps = fire(Shot { stop, ..PISTON });
        let last = steps.last().unwrap().chassis;
        assert!(last.abs() < 0.1, "{stop}: {last}");
    }
}
#[test]
fn a_shaft_only_gives_its_own_push_to_what_it_hits() {
    // Wherever it hits, also in the step in which it would arrive.
    for gap in [0.2, 0.4, 0.5, 0.55, 0.6, 0.65, 0.7] {
        let steps = fire(Shot {
            block: Some(gap),
            ..PISTON
        });
        let fastest = steps.iter().fold(0_f32, |a, s| a.max(s.block));
        // 25 kg brought to speed by 10 kN over the gap, and 10 kN for the rest of 0.23 s.
        let most = (25. * (800. * gap).sqrt() + 10_000. * 0.234) / 500.;
        assert!(
            fastest > 0.3 && fastest < most,
            "{gap}: {fastest}, at most {most}"
        );
    }
}
