//! Display-resolution placement guides and the workshop minimap.
pub(super) mod help;
mod ink;
mod minimap;
use super::{Editor, Mode, catalog::Catalog, viewport::View};
use crate::{
    frontend::{MenuCamera, Navigation, Page},
    legacy_ui::Output,
};
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use ink::{Drawing, Ink};
use minimap::{Layout, Variant};

const REGION: &str = "3d component placeholder";
pub(super) const ORIENTATION: &str = "workshop minimap orientation";
pub(super) const PIN: &str = "workshop minimap pin";
pub(super) const FIT: &str = "workshop fit areas";
// Fixed workshop coordinates shared by the artwork and the pointer hit regions.
const MAP_PANEL: Rect = Rect::new(7., 7., 158., 84.);
const MAP_TOOLBAR: Rect = Rect::new(7., 7., 45., 18.5);
const MAP_DIVIDER: f32 = 88.;
const TOP_VIEW: Rect = Rect::new(11., 11., MAP_DIVIDER - 4., 80.);
const SIDE_VIEW: Rect = Rect::new(MAP_DIVIDER + 4., 20., 154., 80.);
fn header_links(right: f32) -> impl Iterator<Item = (&'static str, Rect)> {
    [FIT, ORIENTATION, PIN]
        .into_iter()
        .enumerate()
        .map(move |(i, name)| {
            let x = right - 37. + i as f32 * 12.;
            (name, Rect::new(x, 7., x + 12., 18.5))
        })
}

fn diagram_axes(follow_camera: bool, heading: f32, camera: Quat) -> [Vec3; 2] {
    if follow_camera {
        return [camera * Vec3::X; 2];
    }
    let front = Quat::from_rotation_y(-heading);
    [front * Vec3::X, front * Vec3::NEG_Z]
}

fn draw_links(d: &mut Drawing, editor: &Editor, hover: &str, right: f32) {
    for (name, rect) in header_links(right) {
        let c = rect.center();
        let follow = editor.minimap_follows_camera;
        let pinned = editor.minimap_pinned;
        let active = match name {
            FIT => editor.show_fit_areas,
            ORIENTATION => follow,
            _ => pinned,
        };
        let ink = if hover == name {
            WHITE
        } else if active {
            TEAL
        } else {
            MUTED
        };
        if active || hover == name {
            let pad = Vec2::new(1.4, 1.4);
            let a = rect.min + pad;
            let b = rect.max - pad;
            d.fill(
                &[a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)],
                if active {
                    [55, 107, 99, 160]
                } else {
                    [64, 77, 80, 145]
                },
            );
        }
        let at = |x, y| c + Vec2::new(x, y) * 0.61;
        if name == FIT {
            let plane = [at(0., -4.4), at(5.4, -1.4), at(0., 1.6), at(-5.4, -1.4)];
            if active {
                d.fill(&plane, [84, 212, 142, 175]);
            }
            d.outline(&plane, 0.9, ink);
            d.stroke(at(-5.4, 1.3), at(0., 4.3), 0.9, ink);
            d.stroke(at(0., 4.3), at(5.4, 1.3), 0.9, ink);
        } else if name == ORIENTATION && follow {
            let body = [at(-5., -3.), at(1.7, -3.), at(1.7, 3.), at(-5., 3.)];
            d.fill(&body, [93, 173, 164, 92]);
            d.outline(&body, 1., ink);
            d.outline(
                &[at(1.7, -1.), at(5., -2.8), at(5., 2.8), at(1.7, 1.)],
                0.95,
                ink,
            );
        } else if name == ORIENTATION {
            let arrow = [at(0., -5.), at(4., 4.), at(0., 2.), at(-4., 4.)];
            d.fill(&arrow, [127, 163, 165, 73]);
            d.outline(&arrow, 1., ink);
        } else {
            let rot = Vec2::from_angle(if pinned { 0. } else { 0.58 });
            let p = |x, y| c + rot.rotate(Vec2::new(x, y)) * 0.65;
            let head = [
                p(-2.8, -4.5),
                p(2.8, -4.5),
                p(2., -3.1),
                p(1.9, -0.5),
                p(3.2, 1.3),
                p(-3.2, 1.3),
                p(-1.9, -0.5),
                p(-2., -3.1),
            ];
            if pinned {
                d.fill(&head, ink);
            }
            d.outline(&head, 0.95, ink);
            d.stroke(p(0., 1.4), p(0., 4.9), 0.95, ink);
        }
    }
}

const TEAL: Ink = [131, 222, 210, 255];
const WARM: Ink = [255, 170, 90, 255];
const WHITE: Ink = [225, 236, 237, 255];
const MUTED: Ink = [162, 180, 185, 255];
const DARK: Ink = [23, 29, 31, 222];

#[derive(Component)]
pub(super) struct GuideLayer;

pub(super) fn project(view: &View, point: Vec3) -> Option<Vec2> {
    let p = view.pose.rotation.inverse() * (point - view.pose.translation);
    if p.z >= -0.02 {
        return None;
    }
    let scale = -0.5 / (p.z * (std::f32::consts::FRAC_PI_4 * 0.5).tan());
    Some(Vec2::splat(0.5) + Vec2::new(p.x, -p.y) * scale)
}

fn hull(mut v: Vec<Vec2>) -> Vec<Vec2> {
    v.retain(|p| p.is_finite());
    v.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    v.dedup();
    if v.len() < 3 {
        return v;
    }
    let mut ring: Vec<Vec2> = Vec::new();
    for (reverse, count) in [(false, v.len()), (true, v.len() - 1)] {
        let base = ring.len().saturating_sub(1);
        for i in 0..count {
            let p = v[if reverse { v.len() - 2 - i } else { i }];
            while ring.len() >= base + 2 {
                let a = ring[ring.len() - 2];
                let b = ring[ring.len() - 1];
                if (b - a).perp_dot(p - b) > 0. {
                    break;
                }
                ring.pop();
            }
            ring.push(p);
        }
    }
    ring.pop();
    ring
}

fn screen(view: &View, points: impl IntoIterator<Item = Vec3>) -> Option<Vec<Vec2>> {
    points
        .into_iter()
        .map(|p| project(view, p).map(|p| p * 360.))
        .collect()
}

/// The shell and components use the same isotropic scale within each diagram.
fn diagram(
    d: &mut Drawing,
    frame: minimap::Frame,
    shell: &[Vec3],
    part: &[Vec3],
    hits: &[super::placement::FitContact],
    layout: &Layout,
    selected: Variant,
    translation: Vec3,
    active_center: Vec3,
    axis: Vec3,
    top: bool,
    underside: bool,
) {
    let axes = |p: Vec3| minimap::project(p, axis, top);
    let chassis: Vec<_> = shell.iter().copied().map(axes).collect();
    let part = hull(part.iter().copied().map(axes).collect());
    let bounds = frame.viewport;
    let map = |p| frame.map(p);
    if top {
        let floor: Vec<_> = chassis[..shell.len() / 2]
            .iter()
            .copied()
            .map(map)
            .collect();
        d.fill(&floor, [74, 101, 103, 82]);
        d.outline(&floor, 0.8, MUTED);
        let p = bounds.center();
        d.stroke(
            Vec2::new(p.x - 3., p.y),
            Vec2::new(p.x + 3., p.y),
            0.65,
            MUTED,
        );
        d.stroke(
            Vec2::new(p.x, p.y - 3.),
            Vec2::new(p.x, p.y + 3.),
            0.65,
            MUTED,
        );
    } else {
        let casing = hull(chassis.iter().copied().map(map).collect());
        d.fill(&casing, [74, 101, 103, 82]);
        d.outline(&casing, 0.7, [123, 146, 151, 210]);
        let floor = &chassis[..shell.len() / 2];
        let left = floor
            .iter()
            .copied()
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let right = floor
            .iter()
            .copied()
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        d.stroke(map(left), map(right), 1.25, WHITE);
        let edge = if underside {
            part.iter().map(|p| p.y).reduce(f32::min)
        } else {
            part.iter().map(|p| p.y).reduce(f32::max)
        };
        if let Some(y) = edge {
            let x = part.iter().map(|p| p.x).reduce(f32::max).unwrap();
            let p = map(Vec2::new(x, y));
            let x = (p.x + 3.).min(bounds.max.x + 1.);
            let floor_y = map(left).y;
            if bounds.contains(p) && (p.y - floor_y).abs() > 2. {
                d.stroke(Vec2::new(x, p.y), Vec2::new(x, floor_y), 0.7, TEAL);
                for y in [p.y, floor_y] {
                    d.stroke(Vec2::new(x - 1.6, y), Vec2::new(x + 1.6, y), 0.8, TEAL);
                }
            }
        }
    }
    layout.paint(
        d,
        axis,
        top,
        translation,
        (!part.is_empty()).then_some(selected),
        active_center,
        map,
    );
    if part.is_empty() {
        return;
    }
    let shape: Vec<_> = part.into_iter().map(map).collect();
    d.fill(&shape, selected.ink(169));
    d.outline(&shape, 2.0, DARK);
    d.outline(&shape, 1.05, WHITE);
    if top {
        let c = map(axes(active_center));
        d.stroke(c, c, 2.4, DARK);
        d.stroke(c, c, 1.35, WHITE);
    }
    for hit in hits {
        for &[a, b] in &hit.surface.seam {
            d.stroke(map(axes(a)), map(axes(b)), 1.15, WARM);
        }
    }
}

fn draw(
    d: &mut Drawing,
    editor: &Editor,
    view: &View,
    layout: &mut Layout,
    selected: Variant,
    underneath: bool,
    map_visible: bool,
    slice: Option<(Rect, &Image)>,
    hover: &str,
    panel: Rect,
) {
    if !map_visible {
        draw_mounts(d, editor, view);
    }
    let ghost = editor
        .ghost_model
        .as_ref()
        .zip(editor.ghost_pose)
        .filter(|_| editor.pending.is_some());
    let pose = ghost.map_or(Mat4::IDENTITY, |(_, p)| p);
    let points: Vec<_> = ghost
        .into_iter()
        .flat_map(|(model, _)| model.model.objects.iter())
        .filter(|o| o.visible)
        .flat_map(|o| o.positions())
        .map(|p| pose.transform_point3(p))
        .collect();
    if let Some((model, _)) = ghost
        && !map_visible
    {
        let mut triangles = Vec::new();
        for object in model.model.objects.iter().filter(|o| o.visible) {
            let corners: Vec<_> = object
                .positions()
                .map(|p| {
                    let p = pose.transform_point3(p);
                    project(view, Vec3::new(p.x, 0., p.z)).map(|q| q * 360.)
                })
                .collect();
            for face in &object.faces {
                if let [Some(a), Some(b), Some(c)] = face.vertices.map(|i| corners[i]) {
                    triangles.push([a, b, c]);
                }
            }
        }
        d.footprint(&triangles);
    }
    draw_selection(d, editor, view);
    draw_contacts(d, editor, view);
    d.plate(panel.min, panel.max);
    draw_links(d, editor, hover, panel.max.x);
    if panel == MAP_TOOLBAR {
        return;
    }
    let Some(shell) = editor
        .document
        .robot
        .chassis
        .model
        .as_ref()
        .and_then(|m| m.objects.first())
    else {
        return;
    };
    let n = editor.document.robot.chassis.bottom.len();
    if n < 3 || shell.vertices.len() < 2 * n {
        return;
    }
    let shell: Vec<_> = shell.vertices[..2 * n]
        .iter()
        .map(|&p| shell.transform.transform_point3(p))
        .collect();
    let [right, side] = diagram_axes(
        editor.minimap_follows_camera,
        editor.document.robot.heading,
        view.pose.rotation,
    );
    layout.prepare(editor, view, [right, side], pose);
    let bb = points.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), &v| (lo.min(v), hi.max(v)),
    );
    let center = if points.is_empty() {
        Vec3::ZERO
    } else {
        (bb.0 + bb.1) * 0.5
    };
    let translation = pose.w_axis.truncate();
    d.stroke(
        Vec2::new(MAP_DIVIDER, TOP_VIEW.min.y),
        Vec2::new(MAP_DIVIDER, TOP_VIEW.max.y),
        0.45,
        [101, 122, 127, 128],
    );
    let hits = editor.fit_contacts.as_slice();
    let top_frame = layout.frame(TOP_VIEW, &shell, right, true);
    if map_visible {
        minimap::clearance(d, top_frame, &shell[..n], right, slice);
    } else {
        d.clipped(TOP_VIEW, |d| {
            diagram(
                d,
                top_frame,
                &shell,
                &points,
                hits,
                layout,
                selected,
                translation,
                center,
                right,
                true,
                underneath,
            )
        });
    }
    d.clipped(SIDE_VIEW, |d| {
        diagram(
            d,
            layout.frame(SIDE_VIEW, &shell, side, false),
            &shell,
            &points,
            hits,
            layout,
            selected,
            translation,
            center,
            side,
            false,
            underneath,
        )
    });
}

fn draw_mounts(d: &mut Drawing, editor: &Editor, view: &View) {
    for mark in &view.mount_glyphs {
        let active = editor.ghost_pick.as_ref().is_some_and(|p| {
            p.component == mark.pick.component && p.attachment == mark.pick.attachment
        });
        let tint = if active {
            [184, 255, 213, 255]
        } else {
            [117, 207, 159, 228]
        };
        let axis = mark.tip - mark.base;
        if axis.length() > 3.2 {
            let dir = axis.normalize();
            let flank = Vec2::new(-dir.y, dir.x) * 1.8;
            let arrow = [
                mark.tip - dir * 2.6 + flank,
                mark.tip,
                mark.tip - dir * 2.6 - flank,
            ];
            for (w, c) in [(2.1, DARK), (0.95, tint)] {
                d.stroke(mark.base, mark.tip, w, c);
                for edge in arrow.windows(2) {
                    d.stroke(edge[0], edge[1], w, c);
                }
            }
        }
        let ring: Vec<_> = (0..12)
            .map(|i| mark.base + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 12.) * 2.05)
            .collect();
        d.fill(&ring, DARK);
        d.outline(&ring, 0.85, tint);
        if active || axis.length() <= 3.2 {
            d.stroke(mark.base, mark.base, 1.2, tint);
        }
    }
}

fn draw_selection(d: &mut Drawing, editor: &Editor, view: &View) {
    let selected = if let Some((ghost, pose)) = editor
        .ghost_model
        .as_ref()
        .zip(editor.ghost_pose)
        .filter(|_| editor.pending.is_some())
    {
        Some((ghost.model.as_ref(), pose))
    } else {
        editor.selected.filter(|i| *i > 0).and_then(|i| {
            let part = view.assembly.as_ref()?.parts.get(i)?;
            Some((view.models.get(&part.model)?.as_ref(), part.transform))
        })
    };
    let Some((model, pose)) = selected else {
        return;
    };
    let mut triangles = Vec::new();
    for object in model.objects.iter().filter(|o| o.visible) {
        let points: Vec<_> = object
            .positions()
            .map(|p| project(view, pose.transform_point3(p)).map(|p| p * 360.))
            .collect();
        for face in &object.faces {
            if let [Some(a), Some(b), Some(c)] = face.vertices.map(|i| points[i]) {
                triangles.push([a, b, c]);
            }
        }
    }
    d.silhouette(&triangles, super::accent::color(editor), 0.);
}
fn draw_contacts(d: &mut Drawing, editor: &Editor, view: &View) {
    // Double stroke preserves the cut line against both glossy metal and the black viewport.
    for hit in &editor.fit_contacts {
        for tile in &hit.surface.tiles {
            if let Some(poly) = screen(view, tile.iter().copied()) {
                d.fill(&poly, [255, 140, 55, 38]);
            }
        }
    }
    for (width, color) in [(2.5, DARK), (1.2, WARM)] {
        for hit in &editor.fit_contacts {
            for &[a, b] in &hit.surface.seam {
                if let Some(p) = screen(view, [a, b]) {
                    d.stroke(p[0], p[1], width, color);
                }
            }
        }
    }
    let first = editor.fit_contacts.first();
    if let Some(hit) = first {
        // A part entirely above/below the shell has no shared edge. Connect its extremity
        // to the offending plane instead of inventing an outline in empty space.
        if hit.surface.seam.is_empty()
            && hit.component == 0
            && let Some(p) = screen(view, [hit.point, hit.point - hit.normal * hit.depth])
        {
            d.stroke(p[0], p[1], 1., WARM);
        }
        let witness = hit
            .surface
            .seam
            .iter()
            .map(|&[a, b]| {
                let edge = b - a;
                a + edge
                    * ((hit.point - a).dot(edge) / edge.length_squared().max(1e-10)).clamp(0., 1.)
            })
            .min_by(|a, b| {
                a.distance_squared(hit.point)
                    .total_cmp(&b.distance_squared(hit.point))
            })
            .unwrap_or(hit.point);
        if let Some(anchor) = project(view, witness).map(|p| p * 360.)
            && Rect::new(1., 1., 359., 359.).contains(anchor)
        {
            let title = if hit.obstacle == "Chassis panel" {
                "Side panel"
            } else {
                &hit.obstacle
            };
            callout(d, anchor, title, WARM, editor.placement_help_open);
        }
    } else if !editor.ghost_valid
        && let Some(p) = editor
            .ghost_pick
            .as_ref()
            .and_then(|p| project(view, p.position))
    {
        callout(
            d,
            p * 360.,
            "Mount required",
            WARM,
            editor.placement_help_open,
        );
    }
}

fn callout(d: &mut Drawing, anchor: Vec2, title: &str, tint: Ink, help_open: bool) {
    let w = (d.text_width(title, 10.) + 14.).clamp(34., 142.);
    let hud = MAP_PANEL.inflate(3.);
    let help = if help_open {
        Rect::new(194., 3., 357., 148.)
    } else {
        Rect::new(304., 3., 357., 28.)
    };
    let size = Vec2::new(w, 16.);
    let origin = [
        Vec2::new(20., -24.),
        Vec2::new(-20. - w, -24.),
        Vec2::new(20., 14.),
        Vec2::new(-20. - w, 14.),
    ]
    .into_iter()
    .map(|offset| anchor + offset)
    .find(|&at| {
        let rect = Rect::from_corners(at, at + size);
        Rect::new(3., 3., 357., 357.).contains(rect.min)
            && Rect::new(3., 3., 357., 357.).contains(rect.max)
            && rect.intersect(hud).is_empty()
            && rect.intersect(help).is_empty()
    })
    .unwrap_or_else(|| {
        Vec2::new(
            anchor.x.clamp(4., 356. - w),
            if anchor.x > 190. && help_open {
                149.
            } else {
                hud.max.y + 2.
            },
        )
    });
    let edge = Vec2::new(
        anchor.x.clamp(origin.x, origin.x + w),
        (origin.y + 8.).clamp(origin.y, origin.y + 16.),
    );
    d.stroke(anchor, edge, 2.1, DARK);
    d.stroke(anchor, edge, 0.8, tint);
    d.stroke(anchor, anchor, 5., DARK);
    d.stroke(anchor, anchor, 2.8, tint);
    d.plate(origin, origin + Vec2::new(w, 16.));
    d.text(origin + Vec2::new(7., 11.7), title, 10., w - 12., WHITE);
}

pub(super) fn setup(
    mut commands: Commands,
    cameras: Query<Entity, With<MenuCamera>>,
    mut images: ResMut<Assets<Image>>,
) {
    let mut image = Image::new_fill(
        Extent3d::default(),
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    commands.spawn((
        GuideLayer,
        UiTargetCamera(cameras.single().unwrap()),
        GlobalZIndex(18),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            ..default()
        },
        ImageNode::new(images.add(image)).with_mode(bevy::ui::widget::NodeImageMode::Stretch),
        bevy::picking::Pickable::IGNORE,
    ));
}

#[derive(PartialEq)]
pub(super) struct Frame {
    pose: Mat4,
    camera: Mat4,
    model: String,
    document: u64,
    valid: bool,
    help_open: bool,
    map_visible: bool,
    slice_revision: Option<u64>,
    follow_camera: bool,
    pinned: bool,
    fit_areas: bool,
    expanded: bool,
    hovered_link: Option<&'static str>,
    contacts: Vec<(usize, Vec3, f32)>,
    underside: bool,
    size: usize,
    selected: Variant,
    selected_index: Option<usize>,
    accent: [u8; 4],
    moving: Option<usize>,
    mount: Option<(usize, u32)>,
    glyphs: Vec<(usize, Option<u32>, Vec2, Vec2)>,
}

pub(super) fn update(
    editor: Res<Editor>,
    view: Res<View>,
    catalog: Res<Catalog>,
    map: Res<super::fit_map::Overlay>,
    nav: Res<Navigation>,
    mut output: ResMut<Output>,
    ui: Res<crate::legacy_ui::State>,
    windows: Query<&Window>,
    mut layer: Single<(&mut Node, &ImageNode), With<GuideLayer>>,
    mut images: ResMut<Assets<Image>>,
    mut last: Local<Option<Frame>>,
    mut layout: Local<Layout>,
) {
    let active = nav.page == Page::Workshop
        && editor.mode == Mode::Components
        && editor.dialog.is_none()
        && editor.document.robot.chassis.model.is_some();
    let expanded = editor.minimap_pinned
        || (!editor.minimap_folded
            && (editor.pending.is_some() || editor.show_fit_areas || map.inspecting));
    let panel = if expanded { MAP_PANEL } else { MAP_TOOLBAR };
    output
        .hits
        .retain(|h| h.name != ORIENTATION && h.name != PIN && h.name != FIT);
    let region = output.regions.get(REGION).copied().filter(|_| active);
    let (node, image) = &mut *layer;
    let Some(region) = region else {
        node.display = Display::None;
        *last = None;
        return;
    };
    let pose = editor.ghost_pose.unwrap_or(Mat4::IDENTITY);
    let origin = output.origin + region.min * output.scale;
    let extent = region.size() * output.scale;
    node.display = Display::Flex;
    node.left = px(origin.x);
    node.top = px(origin.y);
    node.width = px(extent.x);
    node.height = px(extent.y);
    let dpi = windows.single().map_or(1., |w| w.resolution.scale_factor());
    let size = (extent.x * dpi).ceil().clamp(360., 2048.) as usize;
    let underside = editor
        .pending
        .as_ref()
        .and_then(|key| catalog.components.get(key))
        .is_some_and(|a| a.mounts_under_floor());
    let key = editor.pending.as_deref().unwrap_or_default();
    let class = catalog
        .components
        .get(key)
        .map_or("", |asset| asset.definition.value("base"));
    let settings = editor
        .moving
        .and_then(|i| editor.document.robot.components.get(i))
        .map(|c| &c.settings);
    let selected = Variant::new(key, class, settings);
    let frame = Frame {
        pose,
        camera: if editor.minimap_follows_camera
            || editor.pending.is_some()
            || editor.selected.is_some()
        {
            view.pose.to_matrix()
        } else {
            Mat4::IDENTITY
        },
        model: editor
            .ghost_model
            .as_ref()
            .map_or_else(String::new, |m| m.key.clone()),
        selected,
        selected_index: editor.selected,
        accent: super::accent::color(&editor),
        moving: editor.moving,
        mount: editor
            .ghost_pick
            .as_ref()
            .and_then(|p| Some((p.component, p.attachment?))),
        glyphs: view
            .mount_glyphs
            .iter()
            .map(|m| (m.pick.component, m.pick.attachment, m.base, m.tip))
            .collect(),
        document: editor.document.revision,
        valid: editor.ghost_valid,
        help_open: editor.placement_help_open,
        map_visible: map.inspecting,
        slice_revision: map.anchor.map(|_| map.revision),
        follow_camera: editor.minimap_follows_camera,
        pinned: editor.minimap_pinned,
        fit_areas: editor.show_fit_areas,
        expanded,
        hovered_link: header_links(panel.max.x)
            .find(|(name, _)| *name == ui.hover)
            .map(|(name, _)| name),
        contacts: editor
            .fit_contacts
            .iter()
            .map(|h| (h.component, h.point, h.depth))
            .collect(),
        underside,
        size,
    };
    if last.as_ref() != Some(&frame) {
        *last = Some(frame);
        let mut drawing = Drawing::new(size);
        draw(
            &mut drawing,
            &editor,
            &view,
            &mut layout,
            selected,
            underside,
            map.inspecting,
            map.slice(&images),
            &ui.hover,
            panel,
        );
        if let Some(mut texture) = images.get_mut(&image.image) {
            if texture.width() != size as u32 {
                texture.resize(Extent3d {
                    width: size as u32,
                    height: size as u32,
                    depth_or_array_layers: 1,
                });
            }
            texture.data = Some(drawing.pixels.rgba);
        }
    }
    if editor.document.robot.chassis.model.is_some() {
        for (link, button) in header_links(panel.max.x) {
            let unit = region.size() / 360.;
            output.hits.push(crate::legacy_ui::layout::Hit {
                name: link.into(),
                owner: link.into(),
                kind: "Button".into(),
                rect: Rect::from_corners(
                    region.min + button.min * unit,
                    region.min + button.max * unit,
                ),
                clip: region,
                editable: false,
                max_chars: 0,
                horizontal: false,
                reversed: false,
            });
        }
    }
}
