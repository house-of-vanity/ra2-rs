//! Opt-in end-to-end workshop exercise using original widget actions.
use super::{
    Editor, Mode,
    catalog::Catalog,
    controls,
    viewport::{Pick, View},
};
use crate::{
    Options,
    legacy_ui::{Events, Output, State, UiEvent},
};
use bevy::{
    audio::AudioSinkPlayback,
    prelude::*,
    render::view::screenshot::{Screenshot, save_to_disk},
};

#[derive(Default)]
pub struct Check {
    stage: usize,
    entered: f64,
    part_point: Vec2,
    auto_position: Vec3,
    auto_parts: usize,
    map_button: Rect,
    window_size: UVec2,
}
#[allow(clippy::too_many_arguments)]
pub fn run(
    options: Res<Options>,
    time: Res<Time<Real>>,
    mut check: Local<Check>,
    mut editor: ResMut<Editor>,
    catalog: Res<Catalog>,
    mut view: ResMut<View>,
    mut ui: ResMut<State>,
    output: Res<Output>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    fit_map: Res<super::fit_map::Overlay>,
    mut events: ResMut<Events>,
    mut commands: Commands,
    mut exit: MessageWriter<crate::shutdown::ExitRequest>,
    music: Query<&AudioSink, With<crate::frontend::WorkshopMusic>>,
    mut window: Single<(Entity, &mut Window), With<bevy::window::PrimaryWindow>>,
) {
    if !options.editor_smoke_test
        || time.elapsed_secs_f64() - check.entered < if check.stage == 0 { 3.0 } else { 0.8 }
    {
        return;
    }
    let click = |events: &mut Events, name: &str| {
        events.0.push(UiEvent::Activate {
            double: false,
            name: name.into(),
            owner: String::new(),
            point: Vec2::ZERO,
        });
    };
    let press = |commands: &mut Commands, code, logical, down: bool| {
        commands.write_message(bevy::input::keyboard::KeyboardInput {
            key_code: code,
            logical_key: logical,
            state: if down {
                bevy::input::ButtonState::Pressed
            } else {
                bevy::input::ButtonState::Released
            },
            text: None,
            repeat: false,
            window: window.0,
        });
    };
    use bevy::input::keyboard::Key;
    let map_button = || {
        let region = output.regions["3d component placeholder"];
        let button = output
            .hits
            .iter()
            .find(|h| h.name == super::guides::PIN)
            .unwrap()
            .rect;
        Rect::from_corners(
            (button.min - region.min) / region.size(),
            (button.max - region.min) / region.size(),
        )
    };
    let shot = |commands: &mut Commands, name: &str| {
        std::fs::create_dir_all("logs").unwrap();
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(format!("logs/editor-{name}.png")));
    };
    match check.stage {
        0 => {
            let music = music
                .single()
                .expect("Workshop music must have an audio sink");
            assert!(!music.is_paused() && !music.empty());
            assert!(output.hits.iter().any(|h| h.name == "chassis button"));
            shot(&mut commands, "overview");
        }
        1 => click(&mut events, "chassis button"),
        2 => click(&mut events, "structure design button"),
        3 => click(&mut events, "rectangle checkbox"),
        4 => shot(&mut commands, "base"),
        5 => click(&mut events, "step 2 button"),
        6 => {
            assert!(editor.document.robot.chassis.model.is_some());
            shot(&mut commands, "top");
        }
        7 => click(&mut events, "finished button"),
        8 => click(&mut events, "armor button"),
        9 => shot(&mut commands, "armor"),
        10 => {
            click(&mut events, "armor:2");
            click(&mut events, "components button");
        }
        11..=14 => {
            let (class, pos) = match check.stage {
                11 => ("ControlBoard", Vec3::new(0.0, 0.0, 0.3)),
                12 => ("Battery", Vec3::new(0.0, 0.0, -0.3)),
                13 => ("SpinMotor", Vec3::new(-0.45, 0.0, 0.0)),
                _ => ("SpinMotor", Vec3::new(0.45, 0.0, 0.0)),
            };
            let asset = catalog
                .components
                .values()
                .find(|a| {
                    a.definition.value("base") == class
                        && (class != "Battery" || a.key.ends_with("/battpack1.txt"))
                        && !a.key.contains("/styles/")
                        && a.definition.value("hidden") != "1"
                })
                .unwrap();
            editor.attach_angle = if check.stage == 14 {
                std::f32::consts::PI
            } else {
                0.0
            };
            editor.component = asset.key.clone();
            editor.pending = Some(asset.key.clone());
            controls::attach(
                &mut editor,
                &catalog,
                &Pick {
                    attachment: None,
                    component: 0,
                    position: pos,
                    normal: Vec3::Y,
                    face: 0,
                    uv: Vec2::ZERO,
                },
                &view,
            )
            .unwrap();
        }
        15 => shot(&mut commands, "components"),
        16 => click(&mut events, "wiring button"),
        17 => click(&mut events, "new analog"),
        18 => {
            ui.values.insert("control name".into(), "Drive".into());
            editor.key_positive = 17;
            editor.key_negative = 31;
            click(&mut events, "ok button");
        }
        19 => {
            editor.selected = Some(3);
            editor.binding_actions = [1, 2];
            editor.dialog = Some(super::Dialog::Connection);
            editor.ui_revision += 1;
        }
        20 => shot(&mut commands, "wiring-dialog"),
        21 => click(&mut events, "ok button"),
        22 => {
            assert_eq!(editor.document.robot.bindings.len(), 2);
            shot(&mut commands, "wiring");
        }
        23 => click(&mut events, "paintshop button"),
        24 => {
            editor.color = [190, 40, 20, 255];
            click(&mut events, "paint entire");
        }
        25 => shot(&mut commands, "paint"),
        26 => click(&mut events, "overview button"),
        27 => {
            events.0.push(UiEvent::Value {
                name: "bot name textbox".into(),
                value: "ra2-rs compatibility check".into(),
            });
            click(&mut events, "snapshot button");
        }
        28 => {
            assert!(editor.document.robot.snapshot.is_some());
            controls::save(
                &mut editor,
                std::path::Path::new("logs/editor-compatibility.bot"),
            )
            .unwrap();
            let decoded =
                ra2_formats::bot::decode(&std::fs::read("logs/editor-compatibility.bot").unwrap())
                    .unwrap();
            assert_eq!(decoded.components.len(), 5);
            assert_eq!(decoded.controllers.len(), 1);
            assert_eq!(decoded.bindings.len(), 2);
            assert!(decoded.snapshot.is_some());
            assert_eq!(editor.mode, Mode::Overview);
            shot(&mut commands, "saved");
        }
        29 => {
            click(&mut events, "components button");
            editor.selected = None;
            editor.ui_revision += 1;
        }
        30 => {
            let rect = output.regions["3d component placeholder"];
            let point = (1..80)
                .flat_map(|x| (1..80).map(move |y| Vec2::new(x as f32, y as f32) / 80.))
                .map(|uv| rect.min + uv * rect.size())
                .find(|p| {
                    view.pick(*p, rect, true)
                        .is_some_and(|hit| hit.component == 3)
                })
                .expect("Selected part must be visible");
            assert!(!output.hits.iter().any(|h| h.name == "remove button"));
            check.part_point = point;
            events.0.push(UiEvent::Activate {
                name: "3d component placeholder".into(),
                owner: String::new(),
                point,
                double: false,
            });
        }
        31 => {
            assert_eq!(editor.selected, Some(3));
            assert_eq!(editor.moving, None);
            assert!(output.hits.iter().any(|h| h.name == "remove button"));
            events.0.push(UiEvent::Activate {
                name: "3d component placeholder".into(),
                owner: String::new(),
                point: check.part_point,
                double: true,
            });
        }
        32 => {
            assert_eq!(editor.moving, Some(3));
            assert!(
                editor
                    .ghost_pose
                    .unwrap()
                    .abs_diff_eq(view.assembly.as_ref().unwrap().parts[3].transform, 1e-5)
            );
            let rect = output.regions["3d component placeholder"];
            events.0.push(UiEvent::Activate {
                name: "3d component placeholder".into(),
                owner: String::new(),
                point: rect.min + Vec2::splat(4.),
                double: false,
            });
        }
        33 => {
            assert_eq!(editor.moving, None);
            assert_eq!(editor.selected, Some(3));
            events.0.push(UiEvent::Activate {
                name: "3d component placeholder".into(),
                owner: String::new(),
                point: check.part_point,
                double: false,
            });
        }
        34 => {
            editor.attach_offset += editor.document.robot.chassis.height - 0.035;
            super::placement::update_preview(&mut editor, &catalog, &view);
        }
        35 => {
            assert!(!editor.ghost_valid && !editor.fit_contacts.is_empty());
            shot(&mut commands, "blocked-fit");
        }
        36 => {
            editor.attach_offset = editor.document.robot.components[3].mounting.offset;
            let origin = editor.document.robot.components[3].mounting.position;
            let mut destination = None;
            for distance in [0.03, 0.06, 0.12, 0.20] {
                for direction in [Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z] {
                    let pick = Pick {
                        attachment: None,
                        component: 0,
                        position: origin + direction * distance,
                        normal: Vec3::Y,
                        face: 0,
                        uv: Vec2::ZERO,
                    };
                    if super::placement::pose(&editor, &catalog, &pick, &view).is_ok() {
                        destination = Some(pick);
                        break;
                    }
                }
                if destination.is_some() {
                    break;
                }
            }
            editor.ghost_pick =
                Some(destination.expect("At least one nearby free placement must exist"));
            super::placement::update_preview(&mut editor, &catalog, &view);
            if !editor.ghost_valid {
                panic!(
                    "Move preview: {:?}",
                    super::placement::pose(
                        &editor,
                        &catalog,
                        editor.ghost_pick.as_ref().unwrap(),
                        &view
                    )
                );
            }
            assert!(
                editor.ghost_valid,
                "Moved component should ignore its previous collision shape"
            );
        }
        37 => {
            shot(&mut commands, "move-guides");
            assert!(
                output
                    .hits
                    .iter()
                    .any(|h| h.name == super::guides::help::TOGGLE)
            );
            events.0.push(UiEvent::DoubleMiddle {
                name: "3d component placeholder".into(),
                point: check.part_point,
            });
        }
        38 => {
            assert!(editor.floor_snap);
            let pose = editor.ghost_pose.unwrap();
            let min = editor
                .ghost_model
                .as_ref()
                .unwrap()
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| pose.transform_point3(p).y)
                .reduce(f32::min)
                .unwrap();
            assert!((min - super::placement::FLOOR_CLEARANCE).abs() < 0.0001);
            let pick = editor.ghost_pick.clone().unwrap();
            controls::attach(&mut editor, &catalog, &pick, &view).unwrap();
            assert_eq!(editor.document.robot.components.len(), 5);
            assert_eq!(editor.document.robot.bindings.len(), 2);
            assert!(
                editor.document.robot.components[3]
                    .mounting
                    .position
                    .abs_diff_eq(pick.position, 1e-5)
            );
            assert!(editor.document.undo());
            assert!(
                editor.document.robot.components[3]
                    .mounting
                    .position
                    .z
                    .abs()
                    < 1e-5
            );
            editor.ui_revision += 1;
        }
        39 => {
            view.pitch = -0.5;
            view.distance = 2.;
            let caster = catalog
                .components
                .values()
                .find(|a| a.key.ends_with("/caster.txt"))
                .unwrap();
            editor.component = caster.key.clone();
            editor.ui_revision += 1;
            editor.selected_socket = super::placement::default_socket(&caster.model);
            click(&mut events, "attach button");
        }
        40 => {
            let region = output.regions["3d component placeholder"];
            let point = region.min
                + region.size() * super::guides::project(&view, Vec3::new(0.22, 0., 0.22)).unwrap();
            events.0.push(UiEvent::Move {
                name: "3d component placeholder".into(),
                point,
                delta: Vec2::ONE,
            });
            events.0.push(UiEvent::DoubleMiddle {
                name: "3d component placeholder".into(),
                point,
            });
            check.part_point = point;
        }
        41 => {
            assert!(
                editor.ghost_valid && editor.floor_snap,
                "caster fit: {:?}",
                editor.fit_reason
            );
            let pose = editor.ghost_pose.unwrap();
            let top = editor
                .ghost_model
                .as_ref()
                .unwrap()
                .model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
                .map(|p| pose.transform_point3(p).y)
                .reduce(f32::max)
                .unwrap();
            assert!((top + super::placement::FLOOR_CLEARANCE).abs() < 0.0001);
            shot(&mut commands, "caster-under-floor");
            events.0.push(UiEvent::Activate {
                name: "3d component placeholder".into(),
                owner: String::new(),
                point: check.part_point,
                double: false,
            });
        }
        42 => {
            assert!(editor.pending.is_none());
            assert!(
                editor
                    .document
                    .robot
                    .components
                    .last()
                    .unwrap()
                    .definition
                    .to_ascii_lowercase()
                    .contains("caster")
            );
            view.pitch = 0.55;
            let installed = editor.document.robot.components[3].clone();
            let key = ra2_formats::components::normalize(&installed.definition);
            let position = installed.mounting.position + Vec3::X * 0.04;
            editor.attach_angle = std::f32::consts::PI - installed.mounting.twist;
            editor.selected_socket = installed.own_mount;
            editor.component = key.clone();
            editor.ui_revision += 1;
            editor.pending = Some(key);
            editor.floor_snap = false;
            editor.ghost_pick = Some(Pick {
                component: 0,
                normal: Vec3::Y,
                position,
                face: 0,
                attachment: None,
                uv: Vec2::ZERO,
            });
            super::placement::update_preview(&mut editor, &catalog, &view);
        }
        43 => {
            assert!(
                editor
                    .fit_contacts
                    .iter()
                    .any(|hit| hit.component == 3 && !hit.surface.seam.is_empty())
            );
            shot(&mut commands, "part-intersection");
            click(&mut events, super::guides::help::TOGGLE);
        }
        44 => {
            assert!(
                editor.placement_help_open
                    && output
                        .hits
                        .iter()
                        .any(|h| h.name == super::guides::help::BODY)
            );
            shot(&mut commands, "placement-help");
            click(&mut events, super::guides::help::BODY);
        }
        45 => {
            assert!(editor.placement_help_open && editor.pending.is_some() && !editor.floor_snap);
            click(&mut events, super::guides::help::TOGGLE);
        }
        46 => {
            assert!(
                !editor.placement_help_open
                    && !output
                        .hits
                        .iter()
                        .any(|h| h.name == super::guides::help::BODY)
            );
            keys.press(KeyCode::ControlLeft);
        }
        47 => {
            let anchor = fit_map.anchor.expect("Ctrl shows the clearance sheet");
            check.part_point.y = anchor.y;
            shot(&mut commands, "height-map");
            events.0.push(UiEvent::Move {
                name: "3d component placeholder".into(),
                point: Vec2::ZERO,
                delta: Vec2::new(0., -16.),
            });
        }
        48 => {
            assert!(fit_map.anchor.unwrap().y > check.part_point.y + 0.07);
            shot(&mut commands, "height-map-raised");
            assert!(!editor.minimap_follows_camera && !editor.minimap_pinned);
            check.map_button = map_button();
            check.window_size = window.1.resolution.physical_size();
            click(&mut events, super::guides::PIN);
            click(&mut events, super::guides::ORIENTATION);
            view.yaw += 1.1;
        }
        49 => {
            assert!(editor.minimap_follows_camera && editor.minimap_pinned);
            assert_eq!(map_button(), check.map_button);
            window.1.resolution.set_physical_resolution(800, 600);
        }
        50 => {
            assert_eq!(window.1.resolution.physical_size(), UVec2::new(800, 600));
            assert_eq!(map_button(), check.map_button);
            assert!(fit_map.anchor.is_some());
            shot(&mut commands, "height-map-camera-small");
            click(&mut events, super::guides::ORIENTATION);
            click(&mut events, "components button");
        }
        51 => {
            keys.release(KeyCode::ControlLeft);
            view.yaw -= 1.1;
            window
                .1
                .resolution
                .set_physical_resolution(check.window_size.x, check.window_size.y);
            assert!(!editor.minimap_follows_camera);
            assert_eq!(map_button(), check.map_button);
            assert!(editor.pending.is_none() && editor.minimap_pinned);
            assert!(output.hits.iter().any(|h| h.name == super::guides::PIN));
            click(&mut events, super::guides::PIN);
        }
        52 => {
            assert!(!editor.minimap_pinned);
            let pin = output
                .hits
                .iter()
                .find(|h| h.name == super::guides::PIN)
                .unwrap();
            let region = output.regions["3d component placeholder"];
            assert!(
                editor.minimap_folded
                    && (pin.rect.center().x - region.min.x) / region.width() < 0.14
            );
            assert!(output.hits.iter().any(|h| h.name == super::guides::FIT));
            click(&mut events, super::guides::FIT);
            let board = catalog
                .components
                .values()
                .find(|a| a.definition.value("base") == "ControlBoard")
                .unwrap();
            click(&mut events, &format!("component:{}", board.key));
        }
        53 => {
            assert!(editor.show_fit_areas && editor.pending.is_none() && fit_map.anchor.is_some());
            assert!(editor.selected.is_none());
            editor.selected = Some(3);
        }
        54 => {
            assert!(fit_map.anchor.is_some() && editor.moving.is_none());
            let installed = &view.assembly.as_ref().unwrap().parts[3];
            let socket = super::placement::selected_socket(
                &view.models[&installed.model],
                editor.document.robot.components[3].own_mount,
            )
            .unwrap();
            let expected = (installed.transform * socket.transform).w_axis.truncate();
            assert!(fit_map.anchor.unwrap().abs_diff_eq(expected, 1e-5));
            shot(&mut commands, "pinned-fit-areas");
            click(&mut events, "3d component placeholder");
        }
        55 => {
            assert!(editor.selected.is_none() && !editor.catalog_selection);
            assert!(fit_map.anchor.is_none() && !fit_map.inspecting && editor.show_fit_areas);
            shot(&mut commands, "map-no-selection");
            click(&mut events, super::guides::FIT);
            let board = catalog
                .components
                .values()
                .find(|a| a.definition.value("base") == "ControlBoard")
                .unwrap();
            click(&mut events, &format!("component:{}", board.key));
            check.auto_parts = editor.document.robot.components.len();
        }
        56 | 58 => {
            press(&mut commands, KeyCode::ControlLeft, Key::Control, true);
            press(
                &mut commands,
                KeyCode::KeyA,
                Key::Character("a".into()),
                true,
            );
        }
        57 | 59 => {
            assert!(
                editor.suggestions.is_some(),
                "Ctrl+A should start placement search"
            );
            if !editor.suggestions.as_ref().unwrap().shown
                && time.elapsed_secs_f64() - check.entered < 12.
            {
                return;
            }
            assert!(editor.ghost_valid && editor.suggestions.as_ref().unwrap().shown);
            // Every proposal is committed immediately, including repeated Ctrl+A.
            assert_eq!(editor.document.robot.components.len(), check.auto_parts + 1);
            assert_eq!(
                view.assembly.as_ref().unwrap().parts.len(),
                check.auto_parts + 1
            );
            assert_eq!(editor.moving, Some(check.auto_parts));
            let position = super::placement::horizontal_anchor(&editor).unwrap();
            if check.stage == 57 {
                check.auto_position = position;
            } else {
                assert!(position.distance(check.auto_position) > 0.05);
            }
            press(
                &mut commands,
                KeyCode::KeyA,
                Key::Character("a".into()),
                false,
            );
            press(&mut commands, KeyCode::ControlLeft, Key::Control, false);
        }
        60 => {
            assert_eq!(editor.document.robot.components.len(), check.auto_parts + 1);
            shot(&mut commands, "auto-placement");
            events.0.push(UiEvent::Move {
                name: "3d component placeholder".into(),
                point: Vec2::ZERO,
                delta: Vec2::splat(35.),
            });
            click(&mut events, "3d component placeholder");
        }
        61 => {
            assert!(editor.suggestions.is_none());
            assert_eq!(editor.document.robot.components.len(), check.auto_parts + 1);
            press(
                &mut commands,
                KeyCode::KeyM,
                Key::Character("m".into()),
                true,
            );
        }
        62 => {
            assert_eq!(editor.moving, Some(check.auto_parts));
            press(
                &mut commands,
                KeyCode::KeyM,
                Key::Character("m".into()),
                false,
            );
            press(&mut commands, KeyCode::Delete, Key::Delete, true);
        }
        63 => {
            assert_eq!(editor.document.robot.components.len(), check.auto_parts);
            assert!(editor.pending.is_none() && editor.moving.is_none());
            press(&mut commands, KeyCode::Delete, Key::Delete, false);
            assert!(editor.document.undo());
            assert_eq!(editor.document.robot.components.len(), check.auto_parts + 1);
            click(&mut events, "Options button");
        }
        64 => shot(&mut commands, "audio-sliders"),
        65 => {
            info!(
                "EDITOR CHECK PASSED: original GUI, chassis, components, wiring, paint, snapshot, audio, BOT save/read, move, projections and undo"
            );
            exit.write(crate::shutdown::ExitRequest);
        }
        _ => (),
    }
    check.stage += 1;
    check.entered = time.elapsed_secs_f64();
}
