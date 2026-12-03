use super::{BrowserPose, Catalog, Editor, Scene, View, placement, subject};
use crate::editor::{controls, viewport::Pick};
use bevy::{
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

#[derive(Clone)]
struct Choice {
    pick: Pick,
    angle: f32,
    offset: f32,
}

fn floor_pick(at: Vec3) -> Pick {
    Pick {
        component: 0,
        attachment: None,
        position: Vec3::new(at.x, 0., at.z),
        normal: Vec3::Y,
        face: 0,
        uv: Vec2::ZERO,
    }
}

struct Search {
    scene: Scene,
    floor: f32,
    height: f32,
    angle: f32,
    sign: f32,
    old: Option<Vec3>,
    radius: f32,
    green: Vec<Vec3>,
    visited: Vec<Vec3>,
    turns: std::collections::VecDeque<(f32, f32)>,
}

// Opposing side faces may meet at an arbitrary authored angle. Include exact
// alignments as shortcuts; the arc subdivision is independent of these hints.
fn wall_headings(scene: &Scene) -> Vec<f32> {
    let mut fixed = Vec::new();
    let mut moving = Vec::new();
    let add = |out: &mut Vec<Vec2>, n: Vec3| {
        if n.y.abs() > 0.05 || out.len() >= 24 {
            return;
        }
        if let Some(axis) = n.xz().try_normalize()
            && !out.iter().any(|a| a.dot(axis).abs() > 1. - 1e-6)
        {
            out.push(axis);
        }
    };
    if let Some(shell) = scene.chassis.objects.first() {
        let p: Vec<_> = shell.positions().collect();
        for f in &shell.faces {
            let [a, b, c] = f.vertices.map(|i| p[i]);
            add(&mut fixed, (b - a).cross(c - a).normalize_or_zero());
        }
    }
    let collect = |out: &mut Vec<Vec2>, pose: Mat4, shape: &bevy_rapier3d::prelude::Collider| {
        if let Some(hull) = shape.raw.as_convex_polyhedron() {
            let (_, r, _) = pose.to_scale_rotation_translation();
            for f in hull.faces() {
                add(out, r * f.normal);
            }
        }
    };
    for (pose, shape) in &scene.fixed {
        collect(&mut fixed, *pose, shape);
    }
    for m in &scene.moving {
        if let Some(proxies) = &m.proxies {
            for (_, shape) in proxies {
                collect(&mut moving, m.transform, shape);
            }
        }
    }
    let mut yaws = Vec::new();
    for a in moving {
        for &b in &fixed {
            let yaw = b.angle_to(a).rem_euclid(std::f32::consts::PI);
            yaws.extend([yaw, yaw + std::f32::consts::PI]);
        }
    }
    yaws.sort_by(f32::total_cmp);
    yaws.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    yaws
}

impl Search {
    fn new(
        scene: Scene,
        floor: f32,
        height: f32,
        angle: f32,
        sign: f32,
        old: Option<Vec3>,
    ) -> Self {
        // Try the exact current angle first, then all manual 15-degree stops.
        // Each stop owns an angular interval, refined only if it can still fit.
        let step = std::f32::consts::TAU / 24.;
        let order = [
            0, 6, 12, 18, 3, 9, 15, 21, 1, 23, 2, 22, 4, 20, 5, 19, 7, 17, 8, 16, 10, 14, 11, 13,
        ];
        let mut turns: std::collections::VecDeque<_> = order
            .into_iter()
            .map(|i| (i as f32 * step, step * 0.5))
            .collect();
        turns.extend(
            wall_headings(&scene)
                .into_iter()
                .filter(|a| (a - (a / step).round() * step).abs() > 1e-5)
                .map(|a| (a, 0.)),
        );
        let mut radius = 0.0_f32;
        for m in &scene.moving {
            for p in m.model.objects.iter().flat_map(|o| o.positions()) {
                radius = radius.max(m.transform.transform_point3(p).xz().length());
            }
            if let Some(proxies) = &m.proxies {
                for (_, shape) in proxies {
                    if let Some(hull) = shape.raw.as_convex_polyhedron() {
                        for &v in hull.points() {
                            radius = radius.max(m.transform.transform_point3(v).xz().length());
                        }
                    }
                }
            }
        }
        Self {
            scene,
            floor,
            height,
            angle,
            sign,
            old,
            radius,
            green: Vec::new(),
            visited: Vec::new(),
            turns,
        }
    }

    fn next_angle(&mut self) -> Vec<Vec<Choice>> {
        use crate::editor::interior::{Center, Contact, Interior, Surface};
        let Some((yaw, half)) = self.turns.pop_front() else {
            return vec![];
        };
        let mut scene = self.scene.clone();
        let rotation = Mat4::from_rotation_y(yaw);
        for m in &mut scene.moving {
            m.transform = rotation * m.transform;
        }
        let Some(mut space) = scene.space() else {
            self.turns.clear();
            return vec![];
        };
        let root = &scene.moving[0];
        let points = root
            .model
            .objects
            .iter()
            .filter(|o| o.visible)
            .flat_map(|o| o.positions())
            .map(|p| root.transform.transform_point3(p).y);
        let (lo, hi) = points.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), y| {
            (a.min(y), b.max(y))
        });
        // A socket may lie above the roof or below the floor while its model fits.
        let gap = placement::FLOOR_CLEARANCE + 0.00002;
        space.bottom = space.bottom.max(-hi - gap);
        space.top = space.top.min(scene.height - lo + gap);
        if space.bottom > space.top {
            self.turns.clear();
            return vec![];
        }
        let extent = space
            .floor
            .iter()
            .flatten()
            .fold(Rect::EMPTY, |r, &p| r.union_point(p))
            .size();
        let spacing = Vec3::new(extent.x * 0.28, scene.height * 0.32, extent.y * 0.28)
            .max(Vec3::splat(0.035));
        let novel_cell = |c: &super::pockets::Cell| {
            !self.visited.iter().any(|&v| {
                c.vertices()
                    .all(|p| ((p - v) / spacing).length_squared() < 1.)
            })
        };
        let mut cells = space.pockets(0., false);
        cells.retain(novel_cell);
        // Every point of the rotating assembly moves by at most this chord.
        // If even the contracted obstacles cover the domain, skip this whole arc.
        let sweep = 2. * self.radius * (half * 0.5).sin();
        if sweep > 0.00025
            && (!cells.is_empty()
                || space
                    .pockets(sweep, self.visited.is_empty())
                    .iter()
                    .any(novel_cell))
        {
            self.turns.extend([
                (yaw - half * 0.5, half * 0.5),
                (yaw + half * 0.5, half * 0.5),
            ]);
        }
        if cells.is_empty() && self.green.is_empty() {
            return vec![];
        }
        let shell = &scene.chassis.objects[0];
        let interior = Interior::new(shell);
        let center = Center::from_model(&root.model, root.transform);
        let mut contacts: Option<Vec<Contact>> = None;
        let mut points = std::mem::take(&mut self.green);
        for cell in cells {
            let start = points.len();
            for p in cell.samples(self.height, self.floor) {
                if center
                    .as_ref()
                    .is_none_or(|c| interior.contains(&Center { point: c.point + p }))
                {
                    points.push(p);
                }
            }
            if !root.enclosed && points.len() == start {
                // A legal exterior pocket can be just a thin band of contact
                // with a panel. Intersect it analytically with the visible mesh.
                let surfaces = contacts.get_or_insert_with(|| {
                    Surface::panel(shell)
                        .contacts(&Surface::model(&root.model, root.transform))
                        .collect()
                });
                for hit in surfaces {
                    if cell.overlaps(hit.lo, hit.hi)
                        && let Some(supported) = cell.intersection(hit.halfspaces())
                    {
                        points.push(supported.center());
                        break;
                    }
                }
            }
        }
        for part in scene.moving.iter().skip(1).filter(|p| p.enclosed) {
            if let Some(center) = Center::from_model(&part.model, part.transform) {
                points.retain(|p| {
                    interior.contains(&Center {
                        point: center.point + *p,
                    })
                });
            }
        }
        points.retain(|p| yaw != 0. || self.old.is_none_or(|o| o.distance_squared(*p) > 1e-8));
        points.sort_by(|a, b| {
            (a.y - self.floor)
                .abs()
                .total_cmp(&(b.y - self.floor).abs())
        });
        let mut groups: Vec<(Vec3, Vec<Choice>)> = Vec::new();
        for p in points {
            if self
                .visited
                .iter()
                .any(|&v| ((p - v) / spacing).length_squared() < 1.)
            {
                continue;
            }
            let scaled = p / spacing;
            let index = groups
                .iter()
                .position(|(q, _)| q.distance_squared(scaled) < 1.)
                .unwrap_or_else(|| {
                    groups.push((scaled, vec![]));
                    groups.len() - 1
                });
            let choices = &mut groups[index].1;
            if !choices.iter().any(|c| {
                c.pick.position.xz().distance_squared(p.xz()) < 1e-10
                    && (c.offset - self.sign * p.y).abs() < 1e-5
            }) {
                choices.push(Choice {
                    pick: floor_pick(p),
                    angle: self.angle - self.sign * yaw,
                    offset: self.sign * p.y,
                });
            }
        }
        let mut ordered = Vec::new();
        let mut distances = vec![f32::INFINITY; groups.len()];
        let mut next = 0;
        while !groups.is_empty() {
            let (point, choices) = groups.swap_remove(next);
            distances.swap_remove(next);
            ordered.push(choices);
            for ((p, _), d) in groups.iter().zip(&mut distances) {
                *d = d.min(p.distance_squared(point));
            }
            next = distances
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map_or(0, |(i, _)| i);
        }
        ordered
    }
}

type Batch = (Search, Vec<Vec<Choice>>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::fit_map::Moving;
    use bevy_rapier3d::prelude::Collider;
    use std::sync::Arc;

    #[test]
    fn finds_an_elevated_slot_between_manual_rotation_stops() {
        fn model(length: f32, width: f32, height: f32) -> Arc<arena_core::Model> {
            let mut chassis = Editor::default().document.robot.chassis;
            chassis.bottom = arena_core::editor::chassis::rectangle(length, width);
            chassis.top = chassis.bottom.clone();
            chassis.height = height;
            arena_core::editor::chassis::rebuild(&mut chassis).unwrap();
            Arc::new(chassis.model.unwrap())
        }
        let part = model(300., 50., 0.06);
        let (lo, hi) = part.bounds().unwrap();
        let proxy =
            Collider::convex_hull(&part.objects[0].positions().collect::<Vec<_>>()).unwrap();
        let rotation = Quat::from_rotation_y(7.5_f32.to_radians());
        let half_gap = (hi.x - lo.x) * 0.5 - placement::FIT_TOLERANCE + 0.0004;
        let box_at = |half: Vec3, x: f32, y: f32| {
            let verts: Vec<_> = (0..8)
                .map(|i| {
                    Vec3::new(
                        if i & 1 == 0 { -half.x } else { half.x },
                        if i & 2 == 0 { -half.y } else { half.y },
                        if i & 4 == 0 { -half.z } else { half.z },
                    )
                })
                .collect();
            (
                Mat4::from_rotation_translation(rotation, rotation * Vec3::new(x, y, 0.)),
                Collider::convex_hull(&verts).unwrap(),
            )
        };
        let scene = Scene {
            chassis: model(500., 500., 0.3),
            height: 0.3,
            moving: vec![Moving {
                model: part,
                transform: Mat4::IDENTITY,
                proxies: Some(vec![("body".into(), proxy)]),
                passthru: vec![],
                through_hull: false,
                internal: true,
                enclosed: false,
            }],
            fixed: vec![
                box_at(Vec3::new(1., 1., 1.), -1. - half_gap, 0.),
                box_at(Vec3::new(1., 1., 1.), 1. + half_gap, 0.),
                box_at(Vec3::new(1., 0.08, 1.), 0., 0.08),
            ],
        };
        let mut search = Search::new(scene, 0.002, 0.02, 0., 1., None);
        for _ in 0..24 {
            assert!(search.next_angle().is_empty());
        }
        let hit = std::iter::from_fn(|| (!search.turns.is_empty()).then(|| search.next_angle()))
            .find(|batch| !batch.is_empty())
            .expect("narrow diagonal pocket");
        let pick = &hit[0][0];
        assert!(pick.offset > 0.15 && pick.offset < 0.25);
        assert!(
            (pick.angle.to_degrees() + 7.5)
                .rem_euclid(180.)
                .min((-pick.angle.to_degrees() - 7.5).rem_euclid(180.))
                < 0.2
        );
    }
}

async fn next_batch(mut search: Search) -> Batch {
    // Yield regularly so cancelling the preview drops outstanding work.
    while !search.turns.is_empty() {
        let choices = search.next_angle();
        if !choices.is_empty() {
            return (search, choices);
        }
        bevy::tasks::futures_lite::future::yield_now().await;
    }
    (search, vec![])
}

pub(crate) struct Session {
    task: Option<Task<Batch>>,
    remaining: Option<Search>,
    groups: Vec<Vec<Choice>>,
    index: usize,
    revision: u64,
    advance: bool,
    pub shown: bool,
}

pub(in crate::editor) fn request(
    editor: &mut Editor,
    catalog: &Catalog,
    view: &View,
    cache: &super::Cache,
) -> Result<(), String> {
    if let Some(session) = editor.suggestions.as_mut() {
        if session.shown && !session.advance {
            session.index = (session.index + 1) % session.groups.len();
            if session.index == 0
                && let Some(mut search) = session.remaining.take()
            {
                search.visited = session
                    .groups
                    .iter()
                    .filter_map(|g| g.first())
                    .filter(|c| c.pick.component == 0)
                    .map(|c| c.pick.position + Vec3::Y * (c.offset * search.sign))
                    .collect();
                session.task = Some(AsyncComputeTaskPool::get().spawn(next_batch(search)));
            }
            session.advance = true;
        }
        return Ok(());
    }
    if editor.document.robot.chassis.model.is_none() {
        return Err("Build a chassis first".into());
    }
    let green = cache.green_samples(editor, catalog, view);
    if editor.pending.is_none() {
        if editor.selected.is_some_and(|i| i > 0) {
            controls::begin_move(editor, catalog)?;
        } else {
            if !editor.catalog_selection || !catalog.components.contains_key(&editor.component) {
                return Err("Select a component first".into());
            }
            editor.pending = Some(editor.component.clone());
        }
    }
    let old = editor.moving.and_then(|i| {
        let part = view.assembly.as_ref()?.parts.get(i)?;
        let socket =
            placement::selected_socket(view.models.get(&part.model)?, editor.selected_socket)?;
        Some((part.transform * socket.transform).w_axis.truncate())
    });
    let preferred_height = placement::horizontal_anchor(editor).map(|p| p.y);
    let angle = editor.attach_angle;
    editor.move_grab = None;
    editor.attach_offset = 0.;
    editor.floor_snap = false;
    let sockets = view
        .valid_mounts(editor, catalog)
        .into_iter()
        .filter(|p| old.is_none_or(|o| o.distance(p.position) > 0.02))
        .map(|pick| {
            vec![Choice {
                pick,
                angle,
                offset: 0.,
            }]
        })
        .collect::<Vec<_>>();
    let surface = if placement::pending_base_mount(editor, catalog) {
        editor.floor_snap = true;
        editor.ghost_pick = Some(floor_pick(Vec3::ZERO));
        placement::update_preview(editor, catalog, view);
        let mut browser = BrowserPose::default();
        subject(editor, catalog, view, &mut browser).and_then(|s| {
            let mount = placement::selected_socket(s.model, s.socket)?;
            let sign = (s.pose * mount.transform).z_axis.y.signum();
            Some((Scene::capture(editor, catalog, view, &s)?, s.anchor.y, sign))
        })
    } else {
        None
    };
    editor.floor_snap = false;
    editor.ghost_pick = None;
    editor.ghost_pose = None;
    editor.ghost_valid = false;
    editor.fit_contacts.clear();
    let task = surface.map(|(scene, floor, sign)| {
        AsyncComputeTaskPool::get().spawn(async move {
            let mut search = Search::new(
                scene,
                floor,
                preferred_height.unwrap_or(floor),
                angle,
                sign,
                old,
            );
            search.green = green;
            next_batch(search).await
        })
    });
    editor.suggestions = Some(Session {
        task,
        remaining: None,
        groups: sockets,
        index: 0,
        revision: editor.document.revision,
        advance: true,
        shown: false,
    });
    editor.ui_revision += 1;
    Ok(())
}

pub(in crate::editor) fn update(editor: &mut Editor, catalog: &Catalog, view: &View) {
    let Some(mut session) = editor.suggestions.take() else {
        return;
    };
    if session.revision != editor.document.revision || editor.pending.is_none() {
        controls::cancel_move(editor);
        return;
    }
    if let Some(task) = &mut session.task {
        if let Some((search, mut groups)) = check_ready(task) {
            if !search.turns.is_empty() {
                session.remaining = Some(search);
            }
            groups.append(&mut session.groups);
            session.groups = groups;
            session.task = None;
        } else {
            editor.suggestions = Some(session);
            return;
        }
    }
    // A native check can freeze an articulated robot. Spread rejected samples
    // over frames and retain the accepted sample at the head of its group.
    for _ in 0..2 {
        if !session.advance {
            break;
        }
        if session.groups.is_empty() {
            if let Some(search) = session.remaining.take() {
                session.task = Some(AsyncComputeTaskPool::get().spawn(next_batch(search)));
                break;
            }
            controls::cancel_move(editor);
            editor.dialog = Some(crate::editor::Dialog::Message(
                "No alternative placement found".into(),
            ));
            return;
        }
        let choices = &mut session.groups[session.index];
        let choice = &choices[0];
        let previous = (editor.attach_offset, editor.attach_angle);
        editor.attach_offset = choice.offset;
        editor.attach_angle = choice.angle;
        if let Ok((component, _)) =
            placement::checked_candidate(editor, catalog, &choice.pick, view)
        {
            editor.ghost_pick = Some(choice.pick.clone());
            placement::update_preview(editor, catalog, view);
            if let Err(message) = controls::commit_auto_placement(editor, component) {
                editor.dialog = Some(crate::editor::Dialog::Message(message));
                return;
            }
            session.revision = editor.document.revision;
            session.shown = true;
            session.advance = false;
            break;
        }
        (editor.attach_offset, editor.attach_angle) = previous;
        choices.remove(0);
        if choices.is_empty() {
            session.groups.remove(session.index);
            if session.index >= session.groups.len() {
                session.index = 0;
            }
        }
    }
    editor.suggestions = Some(session);
}
