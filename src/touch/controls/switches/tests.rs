use super::*;
use crate::{
    gameplay::RobotInstance,
    touch::controls::{draw, specs},
};
use arena_core::{editor::Workshop, robot::Controller};
use arena_input::Layout;

#[test]
fn overlay_reads_each_native_latch_without_a_finger_on_screen() {
    let mut robot = Workshop::new().robot;
    robot.controllers = vec![
        Controller {
            name: "New Switch".into(),
            position: [1, 0],
            kind: 2,
            keys: vec![vec![1, 0, 16, 0], vec![0, 0, 50, 0]],
        },
        Controller {
            name: "New Switch".into(),
            position: [0, 0],
            kind: 2,
            keys: vec![vec![0, 0, 57, 0]],
        },
    ];
    let mut app = App::new();
    let body = app.world_mut().spawn_empty().id();
    let mut garage = Garage::simulation(RobotInstance::new(0, Entity::PLACEHOLDER, default()));
    garage.bodies.push(body);
    let specs = specs(&robot);
    let mut surface = Surface {
        visible: true,
        window: [874., 402.],
        layout: Layout::auto(&specs, 874. / 402.),
        specs,
        ..default()
    };
    surface.stick.body = Some(body);
    app.insert_resource(surface)
        .insert_resource(garage)
        .init_resource::<Session>()
        .init_resource::<Multiplayer>()
        .insert_non_send(Prediction::default())
        .add_systems(PostUpdate, (draw, update).chain());

    let check = |app: &mut App, expected: [&str; 2]| {
        app.update();
        let world = app.world_mut();
        let mut labels = world
            .query::<(&PartOf, &Switch, &Node)>()
            .iter(world)
            .map(|(part, switch, track)| {
                let caption = world.get::<Text>(switch.label).unwrap().0.as_str();
                let knob = world.entity(switch.knob);
                let fill = knob.get::<BackgroundColor>().unwrap().0;
                let outline = knob.get::<BorderColor>().unwrap().top;
                if caption == "ON" {
                    assert_eq!(track.flex_direction, FlexDirection::RowReverse);
                    assert_eq!(fill, outline);
                } else {
                    assert_eq!(track.flex_direction, FlexDirection::Row);
                    assert_eq!(fill, Color::NONE);
                }
                (part.id.as_str(), caption)
            })
            .collect::<Vec<_>>();
        labels.sort_unstable();
        assert_eq!(labels, [("0-0:0", expected[0]), ("1-0:1", expected[1])]);
    };
    check(&mut app, ["OFF", "OFF"]);
    for (m, space, expected) in [
        (1., 0., ["OFF", "ON"]),
        (0., 0., ["OFF", "ON"]),
        (0., 1., ["ON", "ON"]),
        (1., 0., ["ON", "OFF"]),
    ] {
        app.world_mut()
            .resource_mut::<Garage>()
            .controls
            .evaluate(&robot, &[vec![0., m], vec![space]]);
        check(&mut app, expected);
    }
    app.world_mut().resource_mut::<Garage>().controls = default();
    check(&mut app, ["OFF", "OFF"]);
}
