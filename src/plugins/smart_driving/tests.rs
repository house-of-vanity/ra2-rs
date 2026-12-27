use super::*;
use crate::{
    Options,
    battle::{Phase, ai_tests::parked_match, arena},
    config::GarageConfig,
    gameplay::tyres::{Tread, Tyres},
    settings::EngineSettings,
};

const SECOND: usize = crate::STEP.recip() as usize;
const PIT: f32 = -1.3;

fn course(to: Vec2, steers: bool) -> Course {
    Course {
        robot: 2,
        forward: Vec2::X,
        steers,
        tactic: Tactic::Attack,
        target: Some(1),
        fire: false,
        spin_up: false,
        direction: to.normalize(),
        waiting: false,
        throttle: 1.,
        turn: 0.125,
    }
}

fn beside_a_pit(at: Vec3, forward: Vec2, velocity: Vec2, wheel_x: f32, enabled: bool) -> App {
    let mut app = App::new();
    let world = app.world_mut();
    let context = world.spawn_empty().id();
    let floor = world.spawn(Transform::default()).id();
    let mut arena_state = arena::State::default();
    let corner = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    for [low, high, y] in [[-12., -3., 0.], [3., 12., 0.], [-3., 3., -1.5]] {
        let points = [(low, -9.), (high, -9.), (high, 9.), (low, 9.)];
        let points = points.map(|(x, z)| corner(x, y, z));
        let faces = [[0, 1, 2], [0, 2, 3]];
        arena_state
            .ai_obstacles
            .add_mesh(floor, &points, faces.into_iter());
    }
    let there = Vec3::new(8., 0.3, 0.);
    let robots = [(1, there, Vec2::ZERO), (2, at, velocity)].map(|(id, at, velocity)| {
        let linear = Vec3::new(velocity.x, 0., velocity.y);
        let moving = Velocity {
            linear,
            ..default()
        };
        let mut robot = RobotInstance::new(id, context, GarageConfig::default());
        robot
            .damage
            .health
            .parts
            .push(arena_core::health::PartHealth::new(100., true));
        let at = Transform::from_translation(at);
        let wheels = [-0.35, 0.35].map(|z| Tread {
            component: 0,
            axle: Vec3::Z,
            center: Vec3::new(wheel_x, 0., z),
            ground_reach: 0.3,
            grip: 1.,
            resistance: 0.2,
        });
        robot.bodies.push(
            world
                .spawn((RobotBody, at, moving, Tyres(wheels.into())))
                .id(),
        );
        robot
    });
    let mut session = Session {
        phase: Phase::Playing,
        robots: robots.into(),
        arena_state,
        arenas: vec![crate::content::arenas::Arena {
            key: "bridge".into(),
            name: "Bridge of Doom".into(),
            model: default(),
            preview: default(),
            description: default(),
            modes: default(),
            sliders: default(),
            hazards: default(),
            sounds: default(),
            ringout_y: None,
            king_zone: None,
            presentation: default(),
            ambience: default(),
        }],
        ..default()
    };
    session.drivers.courses.push(Course {
        forward,
        ..course(there.xz(), false)
    });
    app.insert_resource(session);
    install(&mut app, enabled);
    app
}

fn install(app: &mut App, enabled: bool) {
    let mut settings = EngineSettings::default();
    assert!(settings.plugins.is_empty());
    if enabled {
        settings.plugins.insert(ID.into());
    }
    app.insert_resource(settings).init_resource::<Options>();
    let plugin = crate::plugins::REGISTRY
        .iter()
        .find(|p| p.item.id == ID)
        .unwrap();
    (plugin.add)(app);
}

fn drive(app: &mut App) -> (f32, f32) {
    app.world_mut().run_schedule(FixedUpdate);
    let course = &app.world().resource::<Session>().drivers.courses[0];
    (course.throttle, course.turn)
}

#[test]
fn a_robot_brakes_before_a_pit_only_while_the_plugin_is_on() {
    let edge = Vec3::new(-3.6, 0.3, 0.);
    let away = Vec3::new(-10., 0.3, 0.);
    let fast = Vec2::X * 3.;
    let approach =
        |at, forward, speed, enabled| drive(&mut beside_a_pit(at, forward, speed, 0.65, enabled));
    assert!(approach(edge, Vec2::X, fast, true).0 < 0.);
    assert_eq!(approach(edge, Vec2::NEG_X, fast, true).0, 1.);
    assert!(approach(away, Vec2::X, Vec2::ZERO, true).0 > 0.);
    for at in [edge, away] {
        assert_eq!(approach(at, Vec2::X, fast, false), (1., 0.125));
    }
}

#[test]
fn the_same_drop_in_another_arena_does_not_change_the_course() {
    let mut app = beside_a_pit(Vec3::new(-3.6, 0.3, 0.), Vec2::X, Vec2::X * 3., 0.65, true);
    app.world_mut().resource_mut::<Session>().arenas[0].key = "other".into();
    assert_eq!(drive(&mut app), (1., 0.125));
    app.world_mut().resource_mut::<Session>().arenas.clear();
    assert_eq!(drive(&mut app), (1., 0.125));
}

#[test]
fn a_player_can_switch_driving_on_and_off_in_a_match() {
    let mut app = beside_a_pit(Vec3::new(-3.6, 0.3, 0.), Vec2::X, Vec2::X * 3., 0.65, false);
    assert_eq!(drive(&mut app), (1., 0.125));
    app.world_mut()
        .resource_mut::<EngineSettings>()
        .plugins
        .insert(ID.into());
    assert!(drive(&mut app).0 < 0.);
    app.world_mut()
        .resource_mut::<EngineSettings>()
        .plugins
        .clear();
    app.world_mut().resource_mut::<Session>().drivers.courses[0] = course(Vec2::X, false);
    assert_eq!(drive(&mut app), (1., 0.125));
}

#[test]
fn time_upside_down_does_not_count_as_a_stall() {
    let mut app = beside_a_pit(Vec3::new(-10., 0.3, 0.), Vec2::X, Vec2::ZERO, 0.65, true);
    let mut session = app.world_mut().resource_mut::<Session>();
    let body = session.robots[1].bodies[0];
    let course = &mut session.drivers.courses[0];
    (course.throttle, course.turn) = (0., 0.);
    app.world_mut().get_mut::<Transform>(body).unwrap().rotation =
        Quat::from_rotation_z(std::f32::consts::PI);
    for _ in 0..2 * SECOND {
        assert_eq!(drive(&mut app), (0., 0.));
    }
    app.world_mut().get_mut::<Transform>(body).unwrap().rotation = Quat::IDENTITY;
    assert!(drive(&mut app).0 > 0., "backed up as if stuck");
}

#[test]
fn a_robot_brakes_before_its_drive_wheels_reach_the_drop() {
    let at = Vec3::new(-4.3, 0.3, 0.);
    let rolling = Vec2::X * 2.;
    let approach = |wheel_x| drive(&mut beside_a_pit(at, Vec2::X, rolling, wheel_x, true));
    assert_eq!(approach(0.65), (-1., 0.));
    assert!(approach(-0.65).0 >= 0., "brakes for a wheel behind it");
}

#[test]
fn a_robot_slows_down_for_the_next_turn_and_turns_before_it_drives_on() {
    let ahead = Vec2::NEG_Y;
    let rolling = ahead * 4.;
    assert_eq!(follow(ahead, ahead, 8., rolling, 0.4, 0.), (1., 0.));
    assert_eq!(follow(ahead, ahead, 1., rolling, 0.4, 0.), (-1., 0.));
    let (throttle, turn) = follow(ahead, Vec2::NEG_X, 8., rolling, 0.4, 0.);
    assert_eq!((throttle, turn.abs()), (-1., 1.));
    let (throttle, other) = follow(ahead, Vec2::X, 8., Vec2::ZERO, 0.4, 0.);
    assert!(throttle > 0. && throttle < 1., "{throttle}");
    assert_eq!(other, -turn);
}

fn memory() -> Memory {
    Memory {
        body: Entity::PLACEHOLDER,
        radius: 1.,
        front_axle: 0.,
        low_arm: false,
        last_rise: None,
        looks_in: 0.,
        detour: None,
        heat: 0.,
        stalled: 0.,
        freeing: 0.,
        stuck_at: Vec2::ZERO,
        backs: false,
    }
}

fn hall() -> Floors {
    let corners = [[-20., 20.], [20., 20.], [20., -20.], [-20., -20.]];
    let [a, b, c, d] = corners.map(|[x, z]| Vec3::new(x, 0., z));
    Floors::new(&[[a, b, c], [a, c, d]]).unwrap()
}

#[test]
fn a_robot_with_one_wheel_on_the_lip_drives_back_before_it_loses_grip() {
    let floor = hall();
    let at = Vec3::new(-18.8, 0.3, 0.);
    let goal = Vec3::new(-19.9, 0.3, 4.);
    let wheel = Vec3::new(-19.85, 0.2, -0.3);
    for direction in [-1., 1.] {
        let mut course = Course {
            forward: Vec2::new(-0.25, 0.97).normalize() * direction,
            ..course(goal.xz(), false)
        };
        memory().steer(
            &mut course,
            &floor,
            &[],
            at,
            Some((goal, Descent::SlowDown)),
            Velocity::zero(),
            [wheel],
            false,
        );
        assert_eq!((course.throttle * direction, course.turn), (-1., 0.));
    }
}

#[test]
fn a_wheel_already_over_the_edge_does_not_stop_the_robot_driving_back_on() {
    let mut course = course(Vec2::X, false);
    let at = Vec3::new(-19., 0.3, 0.);
    let wheel = Vec3::new(-20.3, 0.2, 0.);
    memory().steer(
        &mut course,
        &hall(),
        &[],
        at,
        Some((Vec3::ZERO, Descent::SlowDown)),
        Velocity::linear(Vec3::X * 0.5),
        [wheel],
        false,
    );
    assert!(course.throttle > 0., "braked while returning to the floor");
}

#[test]
fn a_car_backs_away_with_its_wheels_the_other_way_until_it_is_in_line() {
    let floors = hall();
    let mut memory = memory();
    let mut drive = |aside: f32| {
        let goal = Vec2::from_angle(aside) * 8.;
        let mut course = course(goal, true);
        let goal = Vec3::new(goal.x, 0.3, goal.y);
        let at = Vec3::Y * 0.3;
        memory.steer(
            &mut course,
            &floors,
            &[],
            at,
            Some((goal, Descent::SlowDown)),
            Velocity::zero(),
            [],
            false,
        );
        (course.throttle, course.turn)
    };
    let (forwards, left) = drive(-0.8);
    assert!(forwards > 0. && left == 1., "{forwards} {left}");
    let (backwards, right) = drive(-1.8);
    assert!(backwards < 0. && right == -1., "{backwards} {right}");
    assert!(drive(-0.5).0 < 0., "gives up half way");
    assert!(drive(-0.2).0 > 0.);
    assert!(drive(-0.8).0 > 0.);
}

#[test]
fn a_robot_that_stands_backs_off_and_goes_forward_until_it_is_free() {
    let floors = hall();
    let mut memory = memory();
    let goal = Vec3::new(8., 0.3, 3.);
    let mut drive = |x: f32, speed: f32, seconds: f32| {
        let mut last = (0., 0.);
        for _ in 0..(seconds * SECOND as f32) as usize {
            let mut course = course(goal.xz(), false);
            let at = Vec3::new(x, 0.3, 0.);
            let velocity = Velocity::linear(Vec3::X * speed);
            memory.steer(
                &mut course,
                &floors,
                &[],
                at,
                Some((goal, Descent::SlowDown)),
                velocity,
                [],
                false,
            );
            last = (course.throttle, course.turn);
        }
        last
    };
    assert!(drive(0., 0., 1.).0 > 0.);
    let (gently, turn) = drive(0., 0., 1.);
    assert!(
        gently < -0.5 && gently > -0.8 && turn == 0.,
        "{gently} {turn}"
    );
    assert_eq!(drive(-0.5, 0., 0.9), (-1., 0.));
    assert!(drive(-0.5, 0., 1.).0 > 0.5);
    assert_eq!(drive(-0.5, 0., 2.).1, 1.);
    assert_eq!(drive(-0.5, 0., 4.).1, -1.);
    assert!(drive(1.1, 1., 0.1).1 != 0.);
}

#[test]
fn a_robot_that_frees_itself_rocks_towards_an_edge_but_does_not_roll_over_it() {
    let table = hall();
    let mut memory = memory();
    let goal = Vec3::new(0., 0.3, 0.);
    let mut drive = |speed: f32, seconds: f32| {
        let mut last = 0.;
        for _ in 0..(seconds * SECOND as f32) as usize {
            let mut course = course(goal.xz(), false);
            course.forward = Vec2::X;
            let at = Vec3::new(-19.2, 0.3, 0.);
            let velocity = Velocity::linear(Vec3::X * speed);
            memory.steer(
                &mut course,
                &table,
                &[],
                at,
                Some((goal, Descent::SlowDown)),
                velocity,
                [],
                false,
            );
            last = course.throttle;
        }
        last
    };
    assert!(drive(0., 2.) < 0., "does not rock");
    assert!(drive(-0.5, 0.1) > 0., "rolls on");
}

fn in_the_hall(at: Vec2, forward: Vec2, goal: Vec2, velocity: Vec2) -> (f32, f32) {
    let mut course = Course {
        forward,
        ..course(goal, false)
    };
    let [at, goal] = [at, goal].map(|p| Vec3::new(p.x, 0.3, p.y));
    memory().steer(
        &mut course,
        &hall(),
        &[],
        at,
        Some((goal, Descent::SlowDown)),
        Velocity::linear(Vec3::new(velocity.x, 0., velocity.y)),
        [],
        false,
    );
    (course.throttle, course.turn)
}

#[test]
fn a_robot_at_the_edge_drives_straight_off_it_and_stops_a_slow_roll_over_it() {
    let goal = Vec2::new(-10., 8.);
    let still = Vec2::ZERO;
    for x in [-19.85, -20.1] {
        let at = Vec2::new(x, 0.);
        assert_eq!(in_the_hall(at, Vec2::X, goal, still), (1., 0.), "{x}");
        assert_eq!(in_the_hall(at, Vec2::NEG_X, goal, still), (-1., 0.), "{x}");
    }
    let slow = Vec2::X * -0.7;
    let (throttle, turn) = in_the_hall(Vec2::new(-19.5, 0.), Vec2::X, goal, slow);
    assert_eq!((throttle, turn), (1., 0.));
}

#[test]
fn a_stuck_robot_drives_away_from_a_drop_even_when_it_would_normally_rock_towards_it() {
    let table = hall();
    let at = Vec3::new(-19.85, 0.3, 0.);
    let opponent = Vec3::new(-10., 0.3, 8.);
    for forward in [Vec2::X, Vec2::NEG_X] {
        let mut memory = memory();
        for tick in 0..5 * SECOND {
            let mut course = Course {
                forward,
                ..course(opponent.xz(), false)
            };
            memory.steer(
                &mut course,
                &table,
                &[],
                at,
                Some((opponent, Descent::SlowDown)),
                Velocity::zero(),
                [],
                true,
            );
            assert_eq!(
                (course.throttle * forward.x, course.turn),
                (1., 0.),
                "tick {tick}, facing {forward}"
            );
        }
    }
}

#[test]
fn a_robot_that_turns_beside_an_edge_does_not_creep_towards_it() {
    let at = Vec2::new(-19.4, 0.);
    let goal = Vec2::new(-19.4, 12.);
    let (throttle, turn) = in_the_hall(at, Vec2::NEG_X, goal, Vec2::ZERO);
    assert!(throttle < 0. && turn != 0., "{throttle} {turn}");
}

#[test]
fn a_robot_attacks_an_opponent_at_the_edge_from_the_side_of_the_floor() {
    let opponent = Vec2::new(-19.7, 0.);
    let (throttle, turn) = in_the_hall(Vec2::new(-17., 0.), Vec2::NEG_X, opponent, Vec2::ZERO);
    assert!(throttle > 0.9 && turn.abs() < 0.1, "{throttle} {turn}");
    let (throttle, turn) = in_the_hall(Vec2::new(-18.8, -3.), Vec2::Y, opponent, Vec2::ZERO);
    assert!(throttle > 0.9 && turn.abs() < 0.1, "{throttle} {turn}");
}

#[test]
fn a_robot_attacks_down_a_shallow_step_but_brakes_at_a_pit() {
    let approach = |depth: f32, speed: f32| {
        let profile = [(-5., 0.), (0., 0.), (0., -depth), (5., -depth)];
        let mut triangles = Vec::new();
        for &[(x, y), (next_x, next_y)] in profile.array_windows() {
            let a = Vec3::new(x, y, -5.);
            let b = Vec3::new(x, y, 5.);
            let c = Vec3::new(next_x, next_y, 5.);
            let d = Vec3::new(next_x, next_y, -5.);
            triangles.extend([[a, b, c], [a, c, d]]);
        }
        let floor = Floors::new(&triangles).unwrap();
        let goal = Vec3::new(1.75, 0.2 - depth, 0.);
        let mut course = course(goal.xz(), false);
        memory().steer(
            &mut course,
            &floor,
            &[],
            Vec3::new(-0.75, 0.1, 0.),
            Some((goal, Descent::SlowDown)),
            Velocity::linear(Vec3::X * speed),
            [],
            false,
        );
        course
    };
    assert!(approach(1.5, 1.).throttle < 0., "drove over a drop");
    assert!(
        approach(0.27, 3.).throttle < 0.,
        "accelerated into the step at speed"
    );
    let step = approach(0.27, 1.);
    assert!(
        step.throttle > 0.9 && step.turn.abs() < 0.1,
        "turned away or backed up at a step"
    );
}

#[test]
fn a_low_arm_trails_uphill_but_leads_on_level_ground_and_in_a_fight() {
    let [a, b, c, d] =
        [(-6., -6.), (6., -6.), (6., 6.), (-6., 6.)].map(|(x, z)| Vec3::new(x, 0.25 * x, z));
    let ramp = Floors::new(&[[a, b, c], [a, c, d]]).unwrap();
    let drive = |floor: &Floors, distance: f32, low_arm: bool, steers: bool, axle: f32| {
        let mut driver = memory();
        driver.low_arm = low_arm;
        driver.front_axle = axle;
        let mut course = course(Vec2::X, steers);
        let at = Vec3::Y * 0.2;
        let goal = at + Vec3::X * distance;
        driver.steer(
            &mut course,
            floor,
            &[],
            at,
            Some((goal, Descent::SlowDown)),
            Velocity::zero(),
            [],
            false,
        );
        (course.throttle, course.turn)
    };
    let uphill = drive(&ramp, 4., true, false, 0.);
    assert!(uphill.0 <= 0. && uphill.1.abs() > 0.5, "{uphill:?}");
    for (floor, distance, low_arm, steers, axle) in [
        (&hall(), 4., true, false, 0.),
        (&ramp, 2., true, false, 0.),
        (&ramp, 4., false, false, 0.),
        (&ramp, 4., true, true, 0.),
        (&ramp, 4., true, false, 1.),
    ] {
        assert_eq!(drive(floor, distance, low_arm, steers, axle), (1., 0.));
    }
}

#[test]
fn a_robot_pivoting_on_its_front_axle_brakes_instead_of_rushing_past_the_opponent() {
    let floor = hall();
    let motion = Velocity::linear(Vec3::X * 1.64);
    let mut driver = memory();
    driver.front_axle = 1.31;
    for z in [-6., 6.] {
        let goal = Vec3::new(4.3, 0.3, z);
        let mut course = course(goal.xz(), false);
        driver.steer(
            &mut course,
            &floor,
            &[],
            Vec3::Y * 0.3,
            Some((goal, Descent::SlowDown)),
            motion,
            [],
            false,
        );
        assert!(course.throttle < 0., "accelerates towards {goal}");
        assert!(course.turn * z < 0.);
    }
}

#[test]
fn a_robot_keeps_leaving_a_trap_after_its_front_axle_is_clear() {
    let mut driver = memory();
    driver.front_axle = 1.3;
    driver.heat = ENDURANCE;
    let trap = Rect {
        min: [-3., -3.],
        max: [3., 3.],
    };
    let goal = Vec3::new(1., 0.3, 0.);
    let mut course = course(goal.xz(), false);
    driver.steer(
        &mut course,
        &hall(),
        &[trap],
        Vec3::new(3.4, 0.3, 0.),
        Some((goal, Descent::SlowDown)),
        Velocity::linear(Vec3::X * 0.2),
        [],
        false,
    );
    assert!(course.throttle > 0., "stops with its chassis still exposed");
}

#[test]
fn a_robot_fights_in_a_trap_for_a_while_and_then_leaves_it() {
    let floors = hall();
    let trap = Rect {
        min: [-3., -3.],
        max: [3., 3.],
    };
    let goal = Vec3::new(1.25, 0.3, 0.);
    for start in [-0.5, -2.5] {
        let mut memory = memory();
        for tick in 0..=4 * SECOND {
            let mut course = course(goal.xz(), false);
            let x = (start + tick as f32 / SECOND as f32).min(-0.5);
            memory.steer(
                &mut course,
                &floors,
                &[trap],
                Vec3::new(x, 0.3, 0.),
                Some((goal, Descent::SlowDown)),
                Velocity::linear(Vec3::X),
                [],
                false,
            );
            if tick == 5 * SECOND / 2 {
                assert!(course.turn.abs() < 0.1, "breaks off the attack too soon");
            }
            if tick == 4 * SECOND {
                assert!(course.turn.abs() > 0.5, "stays in the trap from {start}");
            }
        }
    }
}

fn on_the_bridge(
    path: &str,
    start: Vec3,
    opponent: Vec3,
    mut watch: impl FnMut(f32, Vec3, Vec3) -> bool,
) {
    let (mut app, bodies) = parked_match(path, start, opponent);
    install(&mut app, true);
    for step in 0..60 * SECOND {
        app.world_mut().resource_mut::<Session>().immobility[0] = default();
        app.update();
        let [opponent, me] = bodies.map(|b| app.world().get::<Transform>(b).unwrap().translation);
        if watch(step as f32 / SECOND as f32, opponent, me) {
            return;
        }
    }
    panic!("{path} takes more than a minute");
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn scout_fires_without_driving_the_player_or_replaying_a_course_in_an_empty_online_slot() {
    let (mut app, _) = parked_match(
        "AI/Team0/Bot0.bot",
        Vec3::new(9., -0.72, 0.),
        Vec3::new(6.7, -0.72, 0.),
    );
    install(&mut app, false);
    app.world_mut()
        .resource_mut::<Options>()
        .plugins
        .insert(ID.into());
    let controls = |app: &App, slot: usize| {
        app.world().resource::<Session>().robots[slot]
            .controls
            .snapshot()
    };
    let player = controls(&app, 0);
    let fired = (0..SECOND).any(|_| {
        app.update();
        app.world().resource::<Session>().robots[1]
            .states
            .iter()
            .any(|state| state.burst_time > 0.)
    });
    assert!(fired, "Scout did not use its flipper");
    assert_eq!(controls(&app, 0), player);
    let scout = controls(&app, 1);
    app.world_mut().resource_mut::<Session>().network = true;
    app.update();
    assert_eq!(controls(&app, 1), scout);
    assert!(app.world().resource::<Session>().drivers.courses.is_empty());
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn robots_reach_an_opponent_across_the_pit_without_a_fall() {
    for path in [
        "AI/Team0/Bot0.bot",
        "AI/Team0/Bot2.bot",
        "AI/Team8/Bot0.bot",
        "AI/Team10/Bot1.bot",
    ] {
        let (start, opponent) = (Vec3::new(8., -0.72, -6.5), Vec3::new(-7.9, -0.72, 6.4));
        on_the_bridge(path, start, opponent, |_, opponent, me| {
            assert!(me.y > PIT, "{path} fell to {me}");
            me.distance(opponent) < 2.8
        });
    }
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn a_robot_that_pivots_on_its_front_wheels_attacks_from_either_bank() {
    for x in [-9., 9.] {
        let start = Vec3::new(x, -0.72, 3.);
        let opponent = Vec3::new(-x, -0.72, 3.);
        on_the_bridge("AI/Team14/Bot1.bot", start, opponent, |time, player, me| {
            assert!(me.y > PIT, "fell from {start} at {me}");
            assert!(time < 30., "missed the player from {start}, now at {me}");
            me.distance(player) < 2.8
        });
    }
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn a_robot_finds_its_way_out_of_the_pit_and_onto_the_bridge() {
    let (start, opponent) = (Vec3::new(0., -2.23, 3.), Vec3::new(0., -0.18, 0.));
    on_the_bridge("AI/Team0/Bot0.bot", start, opponent, |_, _, me| {
        me.x.abs() < 3. && me.z.abs() < 2.6 && me.y > -0.5
    });
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn a_fast_turning_robot_rounds_the_corner_at_the_top_of_the_ramp() {
    let start = Vec3::new(0., -2.23, 3.);
    for opponent in [Vec3::new(8., -0.72, -6.), Vec3::new(6.7, -0.72, -11.5)] {
        on_the_bridge("AI/Team3/Bot2.bot", start, opponent, |time, player, me| {
            assert!(time < 30., "missed {opponent}, now at {me}");
            me.distance(player) < 2.4
        });
    }
}

#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn robots_attack_at_the_flames_and_do_not_stop_beside_them() {
    for (path, x, z) in [
        ("AI/Team1/Bot1.bot", 4.5, 9.),
        ("AI/Team1/Bot1.bot", 6.7, 11.5),
        ("AI/Team13/Bot0.bot", 4.5, -9.),
    ] {
        let (start, opponent) = (Vec3::new(0., -2.23, 3.), Vec3::new(x, -0.72, z));
        let (mut anchor, mut since, mut touched) = (Vec3::ZERO, 0., false);
        on_the_bridge(path, start, opponent, |time, player, me| {
            let close = me.distance(player) < 2.6;
            touched |= close;
            if close || me.distance(anchor) > 0.3 {
                (anchor, since) = (me, time);
            }
            assert!(time - since < 9., "{path} stands at {me} after {time:.0} s");
            assert!(touched || time < 35., "{path} never reached the player");
            time >= 35.
        });
    }
}
