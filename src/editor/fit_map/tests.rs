use super::*;
use bevy_rapier3d::{parry::query, rapier::math::Pose};

#[test]
fn clearance_ink_fills_every_legal_cell_and_clears_the_rest() {
    let mask = [0, 1, 1, 1, 2, 1, 0];
    let mut rgba = [255; 28];
    Map::paint(&mask, &mut rgba);
    let green = &rgba[4..8];
    assert!(green[1] > green[0] && green[1] > green[2] && (1..255).contains(&green[3]));
    for (zone, pixel) in mask.iter().zip(rgba.chunks_exact(4)) {
        if *zone == 1 {
            assert_eq!(pixel, green);
        } else {
            assert_eq!(pixel[3], 0);
        }
    }
}

fn texel(map: &Map, x: usize, y: usize) -> Vec2 {
    map.area.min + map.area.size() * (Vec2::new(x as f32, y as f32) + 0.5) / N as f32
}

#[test]
fn sloping_wall_must_enclose_the_whole_rotated_board() {
    use arena_core::editor::chassis::{DESIGN_SCALE, rebuild, rectangle};
    let shell_model = |length, bottom_width, top_width, height| {
        let mut chassis = Editor::default().document.robot.chassis;
        chassis.bottom = rectangle(length, bottom_width);
        chassis.top = rectangle(length, top_width);
        chassis.height = height;
        rebuild(&mut chassis).unwrap();
        Arc::new(chassis.model.unwrap())
    };
    let chassis = shell_model(500., 500., 200., 0.4);
    let board = shell_model(100., 70., 70., 0.05);
    let orientation = Mat4::from_rotation_y(0.47);
    let scene = Scene {
        chassis: chassis.clone(),
        height: 0.4,
        fixed: vec![],
        moving: vec![Moving {
            model: board.clone(),
            transform: orientation,
            internal: true,
            enclosed: true,
            proxies: Some(vec![]),
            passthru: vec![],
            through_hull: false,
        }],
    };
    let map = scene.build().unwrap();
    for y in [0.002, 0.2, 0.34] {
        let mask = map.mask(y);
        let mut cases = [0; 3];
        for x in N / 2..N - 2 {
            let z = N / 2;
            let p = texel(&map, x, z);
            let pose = Mat4::from_translation(Vec3::new(p.x, y, p.y)) * orientation;
            // Independent analytic wall: its half-width decreases linearly with height.
            let protrusion = board.objects[0]
                .positions()
                .map(|v| {
                    let v = pose.transform_point3(v);
                    v.x - (250. - 150. * v.y / 0.4) * DESIGN_SCALE
                })
                .fold(f32::NEG_INFINITY, f32::max);
            if protrusion.abs() < 0.00005 {
                continue;
            }
            let center = Center::from_model(&board, pose).unwrap();
            let center_inside = Interior::new(&chassis.objects[0]).contains(&center);
            let cut = board_contact(&board, pose, &chassis.objects[0]);
            assert_eq!(
                center_inside && cut.is_none(),
                protrusion < 0.,
                "manual {p:?} at {y}"
            );
            assert_eq!(mask[z * N + x] == 1, protrusion < 0., "map {p:?} at {y}");
            cases[if protrusion < 0. {
                0
            } else if center_inside {
                1
            } else {
                2
            }] += 1;
        }
        assert!(
            cases[0] > 0 && cases[1] > 0 && (cases[2] > 0 || y == 0.002),
            "inside, crossing with center inside, and outside at {y}: {cases:?}"
        );
    }
}

#[test]
fn recommendations_find_a_thin_pocket_above_an_obstacle() {
    let a = Vec2::splat(-0.5);
    let b = Vec2::new(0.5, -0.5);
    let c = Vec2::splat(0.5);
    let d = Vec2::new(-0.5, 0.5);
    let square = [[a, b, c], [a, c, d]];
    let proxy = |half: Vec3, y: f32| {
        let vertices: Vec<_> = (0..8)
            .map(|i| {
                Vec3::new(
                    if i & 1 == 0 { -half.x } else { half.x },
                    if i & 2 == 0 { -half.y } else { half.y },
                    if i & 4 == 0 { -half.z } else { half.z },
                )
            })
            .collect();
        let shape = Collider::convex_hull(&vertices).unwrap();
        Proxy::from_hull(
            shape.raw.as_convex_polyhedron().unwrap(),
            Mat4::from_translation(Vec3::Y * y),
        )
    };
    let part = proxy(Vec3::splat(0.05), 0.);
    let slab = |y| Volume::between(&proxy(Vec3::new(0.6, 0.05, 0.6), y), &part);
    // The full footprint is covered twice. Only 6 mm remain between shelves.
    let mut space = pockets::Space {
        floor: square.to_vec(),
        volumes: vec![slab(0.05), slab(0.256)],
        bottom: 0.05,
        top: 0.27,
    };
    let cells = space.pockets(0., false);
    assert!(!cells.is_empty());
    assert!(cells.iter().all(|c| (c.center().y - 0.153).abs() < 0.004));
    space.top = 0.135;
    assert!(space.pockets(0., false).is_empty());
}

#[test]
fn height_slices_agree_with_collision_queries_at_texel_centres() {
    let vertices: Vec<_> = [-0.18, 0.18]
        .into_iter()
        .flat_map(|x| {
            [-0.09, 0.09]
                .into_iter()
                .flat_map(move |y| [-0.12, 0.12].into_iter().map(move |z| Vec3::new(x, y, z)))
        })
        .collect();
    let rotation = Quat::from_euler(EulerRot::XYZ, 0.18, 0.6, 0.34);
    let fixed: Vec<_> = vertices
        .iter()
        .map(|&p| rotation * p + Vec3::Y * 0.2)
        .collect();
    // Off-centre socket; include a sloped triangular chassis panel.
    let moving: Vec<_> = vertices
        .iter()
        .map(|&p| p * 0.65 + Vec3::X * 0.08)
        .collect();
    let wall = [
        Vec3::new(-0.2, 0., 0.4),
        Vec3::new(0.5, 0., 0.4),
        Vec3::new(0.25, 0.5, 0.22),
    ];
    let square = [
        Vec2::splat(-0.7),
        Vec2::new(0.7, -0.7),
        Vec2::splat(0.7),
        Vec2::new(-0.7, 0.7),
    ];
    let proxy = |pts: &[Vec3]| {
        Proxy::from_hull(
            &bevy_rapier3d::parry::shape::ConvexPolyhedron::from_convex_hull(pts).unwrap(),
            Mat4::IDENTITY,
        )
    };
    let selected_proxy = proxy(&moving);
    let map = Map::new(
        &[
            [square[0], square[1], square[2]],
            [square[0], square[2], square[3]],
        ],
        vec![
            Volume::between(&proxy(&fixed), &selected_proxy),
            Volume::between(&Proxy::triangle(wall), &selected_proxy),
        ],
        -1.0..=1.,
    );
    let targets = [
        Collider::convex_hull(&fixed).unwrap(),
        Collider::triangle(wall[0], wall[1], wall[2]),
    ];
    let selected = Collider::convex_hull(&moving).unwrap();
    for height in [-0.1, 0., 0.07, 0.2, 0.35, 0.65] {
        let mask = map.mask(height);
        for y in (2..N - 2).step_by(9) {
            for x in (2..N - 2).step_by(9) {
                let p = texel(&map, x, y);
                let pose = Pose::from_translation(Vec3::new(p.x, height, p.y));
                let depth = targets
                    .iter()
                    .filter_map(|t| {
                        query::contact(
                            &pose,
                            selected.raw.as_ref(),
                            &Pose::IDENTITY,
                            t.raw.as_ref(),
                            0.,
                        )
                        .unwrap()
                    })
                    .map(|c| -c.dist)
                    .fold(0.0_f32, f32::max);
                if (depth - placement::FIT_TOLERANCE).abs() > 0.0001 {
                    assert_eq!(
                        mask[y * N + x] == 2,
                        depth > placement::FIT_TOLERANCE,
                        "point {p:?} at {height} depth {depth}"
                    );
                }
            }
        }
    }
}

#[test]
fn concave_base_and_vertical_limits_survive_rasterization() {
    let (a, b, c, d, e) = (Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::splat(0.4), Vec2::Y);
    let map = Map::new(&[[a, b, d], [b, c, d], [a, d, e]], vec![], 0.1..=0.3);
    let clear = map.mask(0.2);
    let blocked = map.mask(0.4);
    assert_eq!(clear[N * N / 4 + N / 4], 1);
    assert_eq!(clear[(N * 4 / 5) * N + N / 2], 0);
    assert!(clear.iter().zip(blocked).all(|(&a, b)| b == 2 * a));
}

#[test]
#[ignore = "uses original installed game assets"]
fn crush_board_and_tank_maps_match_workshop_placements() {
    use super::super::viewport::{self, Pick};
    use bevy::ecs::system::RunSystemOnce;
    let root = crate::test_assets::game_dir();
    let robot =
        ra2_formats::bot::decode(&std::fs::read(root.join("Teams/Team0/Bot0.bot")).unwrap())
            .unwrap();
    assert_eq!(robot.name, "C.R.U.S.H.");
    let catalog = Catalog::load(&root, &mut Default::default()).unwrap();
    let mut world = World::new();
    world.init_resource::<Assets<Image>>();
    world.insert_resource(crate::Options {
        game_dir: root,
        config: Default::default(),
        settings_file: Default::default(),
        editor_file: None,
        editor: true,
        smoke_test: false,
        editor_smoke_test: false,
        workshop_check: false,
        exhibition_check: false,
        multiplayer_check: false,
        destruction: false,
        destruction_check: false,
        damage_demo: false,
        damage_check: false,
    });
    world.run_system_once(viewport::setup).unwrap();
    let mut view = world.remove_resource::<View>().unwrap();
    let frozen = catalog.freeze(&robot).unwrap();
    view.models = frozen
        .models
        .into_iter()
        .map(|m| (m.key, m.model))
        .collect();
    view.collisions = view
        .models
        .iter()
        .map(|(key, m)| (key.clone(), arena_runtime::robot::collision_parts(m)))
        .collect();
    view.assembly = Some(frozen.assembly);
    let board = catalog
        .components
        .values()
        .find(|a| a.definition.value("base") == "ControlBoard")
        .unwrap();
    let mut editor = Editor::default();
    editor.document.robot = robot;
    editor.ghost_pick = Some(Pick {
        component: 0,
        attachment: None,
        face: 0,
        position: Vec3::ZERO,
        normal: Vec3::Y,
        uv: Vec2::ZERO,
    });
    view.pose = Transform::from_xyz(0.7, 2.0, 1.1).looking_at(Vec3::ZERO, Vec3::Y);
    let region = Rect::new(31., 70., 631., 670.);
    let tank = catalog
        .components
        .values()
        .find(|a| a.definition.value("dir") == "airtank_big")
        .unwrap();
    for asset in [board, tank] {
        editor.pending = Some(asset.key.clone());
        editor.selected_socket = placement::default_socket(&asset.model);
        for offset in [0.025, 0.156, 0.23] {
            editor.attach_offset = offset;
            placement::update_preview(&mut editor, &catalog, &view);
            let pose = editor.ghost_pose.unwrap();
            let socket = placement::selected_socket(
                &editor.ghost_model.as_ref().unwrap().model,
                editor.selected_socket,
            )
            .unwrap();
            let anchor = (pose * socket.transform).transform_point3(Vec3::ZERO);
            let mut browser = BrowserPose::default();
            let target = subject(&editor, &catalog, &view, &mut browser).unwrap();
            let map = Scene::capture(&editor, &catalog, &view, &target)
                .unwrap()
                .build()
                .unwrap();
            let mask = map.mask(anchor.y);
            let mut totals = [0; 4];
            let mut first = None;
            for y in (2..N - 2).step_by(9) {
                for x in (2..N - 2).step_by(9) {
                    let zone = mask[y * N + x];
                    if zone == 0 {
                        continue;
                    }
                    let p = texel(&map, x, y);
                    let uv = super::super::guides::project(&view, Vec3::new(p.x, anchor.y, p.y))
                        .unwrap();
                    let pointer = region.min + uv * region.size();
                    let pick = view
                        .placement_pick(pointer, region, &editor, &catalog)
                        .unwrap();
                    assert!(
                        pick.position.xz().abs_diff_eq(p, 0.00001),
                        "cursor at {p:?} picked {:?}",
                        pick.position
                    );
                    let actual = placement::checked_candidate(&editor, &catalog, &pick, &view);
                    let fits = actual.is_ok();
                    let mapped = zone == 1;
                    totals[2 * usize::from(mapped) + usize::from(fits)] += 1;
                    if fits != mapped && first.is_none() {
                        first = Some((p, mapped, actual.err()));
                    }
                }
            }
            println!("height {offset}: counts {totals:?}, first {first:?}");
            assert_eq!(totals[1] + totals[2], 0);
            assert!(totals[0] > 0);
            if asset.key == board.key {
                assert!(totals[3] > 0);
            }
        }
    }
    AsyncComputeTaskPool::get_or_init(|| {
        bevy::tasks::TaskPoolBuilder::new().num_threads(2).build()
    });
    // Ctrl+A installs a suggestion and keeps moving it. Take it out, so that every
    // search starts from the same robot.
    let take_out = |editor: &mut Editor| {
        assert!(editor.document.undo());
        editor.moving = None;
    };
    for clear_board_slot in [false, true] {
        if clear_board_slot {
            let index = editor
                .document
                .robot
                .components
                .iter()
                .position(|c| c.class.eq_ignore_ascii_case("ControlBoard"))
                .unwrap();
            editor.document.remove_component(index).unwrap();
            view.assembly = Some(catalog.freeze(&editor.document.robot).unwrap().assembly);
            // The vacant slot in the native sloped chassis must remain discoverable.
            editor.pending = Some(board.key.clone());
            editor.selected_socket = placement::default_socket(&board.model);
            editor.attach_angle = 0.;
            let start = std::time::Instant::now();
            suggest::request(&mut editor, &catalog, &view, &Cache::default()).unwrap();
            while editor.suggestions.as_ref().is_some_and(|s| !s.shown) {
                suggest::update(&mut editor, &catalog, &view);
                assert!(start.elapsed().as_secs() < 30, "board search timed out");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(editor.ghost_valid && editor.suggestions.as_ref().is_some_and(|s| s.shown));
            let model = &editor.ghost_model.as_ref().unwrap().model;
            let pose = editor.ghost_pose.unwrap();
            let center = Center::from_model(model, pose).unwrap();
            let shell = Interior::new(&view.models["@chassis"].objects[0]);
            for p in model
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| o.positions())
            {
                // Allow numerical contact at an edge of two shell triangles.
                let point = pose.transform_point3(p).lerp(center.point, 0.001);
                assert!(
                    shell.contains(&Center { point }),
                    "recommended board vertex {point:?}"
                );
            }
            take_out(&mut editor);
            editor.suggestions = None;
        }
        for tank in catalog
            .components
            .values()
            .filter(|a| matches!(a.definition.value("dir"), "airtank" | "airtank_big"))
        {
            editor.pending = Some(tank.key.clone());
            editor.selected_socket = placement::default_socket(&tank.model);
            editor.attach_angle = 0.;
            let start = std::time::Instant::now();
            suggest::request(&mut editor, &catalog, &view, &Cache::default()).unwrap();
            loop {
                suggest::update(&mut editor, &catalog, &view);
                if editor.suggestions.as_ref().is_none_or(|s| s.shown) {
                    break;
                }
                assert!(
                    start.elapsed().as_secs() < 30,
                    "search timed out for {}",
                    tank.key
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            println!(
                "{} {:?}, angle {}, result {:?}",
                tank.key,
                start.elapsed(),
                editor.attach_angle.to_degrees(),
                editor.ghost_pick.as_ref().map(|p| p.position)
            );
            if !editor.ghost_valid {
                assert_ne!(
                    tank.definition.value("dir"),
                    "airtank",
                    "the stock air tank fits C.R.U.S.H."
                );
                editor.pending = Some(tank.key.clone());
                editor.ghost_pick = Some(Pick {
                    component: 0,
                    attachment: None,
                    face: 0,
                    position: Vec3::ZERO,
                    normal: Vec3::Y,
                    uv: Vec2::ZERO,
                });
                for turn in 0..12 {
                    editor.attach_angle = turn as f32 * std::f32::consts::PI / 12.;
                    placement::update_preview(&mut editor, &catalog, &view);
                    let mut browser = BrowserPose::default();
                    let target = subject(&editor, &catalog, &view, &mut browser).unwrap();
                    let map = Scene::capture(&editor, &catalog, &view, &target)
                        .unwrap()
                        .build()
                        .unwrap();
                    for i in 0..32 {
                        let h = map.heights.start()
                            + (map.heights.end() - map.heights.start()) * (i as f32 + 0.5) / 32.;
                        assert!(
                            !map.mask(h).contains(&1),
                            "missed green zone {}, yaw={turn}, height={h}",
                            tank.key
                        );
                    }
                }
                continue;
            }
            take_out(&mut editor);
            placement::checked_candidate(
                &editor,
                &catalog,
                editor.ghost_pick.as_ref().unwrap(),
                &view,
            )
            .unwrap();
            editor.suggestions = None;
        }
    }
}

#[test]
#[ignore = "uses original installed game assets"]
fn measure_crowded_native_robot() {
    use std::time::Instant;
    let root = crate::test_assets::game_dir();
    let catalog = Catalog::load(&root, &mut Default::default()).unwrap();
    let mut files = Vec::new();
    crate::content::scan(&root.join("AI"), &mut files).unwrap();
    let robot = files
        .iter()
        .filter(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("bot")))
        .filter_map(|p| ra2_formats::bot::decode(&std::fs::read(p).ok()?).ok())
        .max_by_key(|r| r.components.len())
        .unwrap();
    let frozen = catalog.freeze(&robot).unwrap();
    let board = catalog
        .components
        .values()
        .find(|a| a.definition.value("base") == "ControlBoard")
        .unwrap();
    let socket =
        placement::selected_socket(&board.model, placement::default_socket(&board.model)).unwrap();
    let pose = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) * socket.transform.inverse();
    let fixed = frozen
        .assembly
        .parts
        .iter()
        .filter(|p| p.component > 0 && p.visible)
        .flat_map(|p| {
            arena_runtime::robot::collision_parts(&frozen.models[p.component].model)
                .into_iter()
                .map(move |(_, c)| (p.transform, c))
        })
        .collect();
    let scene = Scene {
        chassis: frozen.models[0].model.clone(),
        height: robot.chassis.height,
        fixed,
        moving: vec![Moving::new(
            board.model.clone(),
            pose,
            board,
            catalog.collisions.get(&board.key),
        )],
    };
    let now = Instant::now();
    let map = scene.build().unwrap();
    let prep = now.elapsed();
    let mut costs = Vec::new();
    let mut rgba = vec![0; N * N * 4];
    for i in 0..96 {
        let start = Instant::now();
        let mask = map.mask(robot.chassis.height * i as f32 / 96.);
        Map::paint(&mask, std::hint::black_box(&mut rgba));
        costs.push(start.elapsed());
    }
    costs.sort();
    println!(
        "{}: {} components, {} convex pairs, prepare {:?}, slice median {:?}, p95 {:?}",
        robot.name,
        robot.components.len() - 1,
        map.volumes.len(),
        prep,
        costs[48],
        costs[91]
    );
}
