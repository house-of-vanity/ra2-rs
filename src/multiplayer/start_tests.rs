use super::*;
use crate::{battle::Session, config::Config, content::robots::Entry};
use std::f32::consts::{FRAC_PI_2, PI};

fn room(computers: &[bool]) -> Multiplayer {
    Multiplayer {
        host: true,
        players: (0..)
            .zip(computers)
            .map(|(slot, &computer)| Player {
                slot,
                computer,
                alias: format!("P{slot}"),
                team: "Team".into(),
                bot_name: "Scout".into(),
                digest: [slot; 32],
                size: 100,
                ready: true,
            })
            .collect(),
        ..default()
    }
}

#[test]
fn slots_decide_the_role_offline_and_the_roster_online() {
    let slots = [0, 1, 2, 3];
    assert_eq!(
        slots.map(|i| battle::starts_as_computer(None, i)),
        [false, true, true, true]
    );
    let net = room(&[false, false, true, false]);
    assert_eq!(
        slots.map(|i| battle::starts_as_computer(Some(&net), i)),
        [false, false, true, false]
    );
}

fn check_starts(path: &str, heading: Option<f32>, network: bool, net: Multiplayer, second: f32) {
    let (mut app, mut robot) = crate::garage::tests::native_garage(path);
    if let Some(heading) = heading {
        robot.heading = heading;
    }
    let saved = robot.heading;
    let root = &app
        .world()
        .resource::<crate::editor::catalog::Catalog>()
        .root;
    let arenas = crate::content::arenas::load(root).unwrap();
    let context = app.world().resource::<crate::garage::Garage>().context;
    app.insert_resource(Config::load(std::path::Path::new("@embedded")).unwrap())
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(net)
        .insert_resource(Session {
            context,
            network,
            arena: arenas.iter().position(|a| a.key == "box").unwrap(),
            arenas,
            library: vec![Entry {
                path: path.into(),
                team: "Team".into(),
                team_key: "team".into(),
                logo: String::new(),
                motto: String::new(),
                robot: Arc::new(robot),
            }],
            selected: [Some(0), Some(0), None, None],
            start: true,
            ..default()
        })
        .add_systems(Update, battle::lifecycle);
    app.update();
    let session = app.world().resource::<Session>();
    assert_eq!(session.error, None);
    assert_eq!(session.robots.len(), 2);
    for (slot, heading) in [saved, second].into_iter().enumerate() {
        let robot = &session.robots[slot];
        assert_eq!(robot.document.as_ref().unwrap().heading, saved);
        let chassis = app.world().get::<Transform>(robot.bodies[0]).unwrap();
        let start = robot.placement.unwrap().rotation.inverse() * chassis.rotation;
        let expected = Quat::from_rotation_y(heading);
        assert!(
            start.angle_between(expected) < 0.01,
            "{path}, network={network}, slot {slot}: {start} instead of {expected}"
        );
    }
}

#[test]
#[ignore = "requires original Scout and arenas (RA2_GAME_DIR)"]
fn the_saved_heading_turns_players_and_not_computers() {
    let scout = "AI/Team0/Bot0.bot";
    check_starts(
        scout,
        Some(FRAC_PI_2),
        true,
        room(&[false, false]),
        FRAC_PI_2,
    );
    check_starts(scout, Some(FRAC_PI_2), true, room(&[false, true]), 0.);
    check_starts(scout, Some(FRAC_PI_2), false, room(&[true, false]), 0.);
}

#[test]
#[ignore = "requires original Roly Poly, LugNut, AI bindings and arenas (RA2_GAME_DIR)"]
fn a_computer_starts_with_its_scripted_nose_forward() {
    check_starts("AI/Team1/Bot0.bot", None, false, default(), PI);
    check_starts("AI/Team9/Bot1.bot", None, false, default(), -FRAC_PI_2);
}
