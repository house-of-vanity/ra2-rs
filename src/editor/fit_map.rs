//! Height slice of the available chassis mounts. The expensive shape-pair work
//! runs once per arrangement and orientation, independently of camera and height.
mod geometry;
mod pockets;
pub(super) mod suggest;
#[cfg(test)]
mod tests;
use super::{
    Editor, Mode,
    catalog::{Catalog, ComponentAsset},
    interior::{Center, Interior, Surface},
    placement,
    viewport::View,
};
use crate::frontend::{Navigation, Page};
use arena_core::Model;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    image::ImageSampler,
    light::NotShadowCaster,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use bevy_rapier3d::prelude::Collider;
use geometry::{Map, N, Proxy, Volume};
use std::sync::Arc;

/// Test the very same forbidden translations used by the height map and Ctrl+A.
/// The panel mesh may be concave, so each actual triangle is tested separately.
pub(super) fn board_contact(
    model: &Model,
    pose: Mat4,
    shell: &arena_core::Object,
) -> Option<placement::FitContact> {
    let board = Proxy::enclosure(model, pose)?;
    let vertices: Vec<_> = shell.positions().collect();
    let mut surface = super::intersection::Intersection::default();
    let mut collider = None;
    let mut contact = None;
    let (lo, hi) = board.bounds();
    for face in &shell.faces {
        let tri = face.vertices.map(|i| vertices[i]);
        let [a, b, c] = tri;
        if a.max(b).max(c).cmplt(lo).any() || a.min(b).min(c).cmpgt(hi).any() {
            continue;
        }
        let blocked = Volume::panel_cut(&Proxy::triangle(tri), &board);
        let depth = blocked
            .planes
            .iter()
            .map(|&(_, d)| d)
            .fold(f32::INFINITY, f32::min);
        if depth <= 0. {
            continue;
        }
        let hull = collider.get_or_insert_with(|| board.collider());
        if let Some(hull) = hull {
            surface.add(
                hull,
                Mat4::IDENTITY,
                &Collider::triangle(a, b, c),
                Mat4::IDENTITY,
            );
        }
        if contact
            .as_ref()
            .is_none_or(|hit: &placement::FitContact| hit.depth < depth)
        {
            let point = surface
                .tiles
                .last()
                .and_then(|tile| tile.first().copied())
                .unwrap_or((a + b + c) / 3.);
            contact = Some(placement::FitContact {
                component: 0,
                surface: Default::default(),
                obstacle: "Chassis panel".into(),
                point,
                normal: (b - a).cross(c - a).normalize_or_zero(),
                depth,
            });
        }
    }
    if let Some(hit) = &mut contact {
        hit.surface = surface;
    }
    contact
}

#[derive(Clone)]
struct Moving {
    model: Arc<Model>,
    transform: Mat4,
    proxies: Option<Vec<(String, Collider)>>,
    passthru: Vec<String>,
    through_hull: bool,
    internal: bool,
    enclosed: bool,
}

impl Moving {
    fn new(
        model: Arc<Model>,
        transform: Mat4,
        asset: &ComponentAsset,
        proxies: Option<&Vec<(String, Collider)>>,
    ) -> Self {
        Self {
            model,
            transform,
            proxies: proxies.cloned(),
            passthru: asset
                .definition
                .value("passthru")
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect(),
            through_hull: asset.passes_through_hull(),
            internal: !placement::may_extend_outside(asset, asset.definition.value("base")),
            enclosed: asset.requires_enclosure(),
        }
    }
}

#[derive(Clone)]
struct Scene {
    chassis: Arc<Model>,
    height: f32,
    moving: Vec<Moving>,
    fixed: Vec<(Mat4, Collider)>,
}

struct Subject<'a> {
    asset: &'a ComponentAsset,
    model: &'a Arc<Model>,
    model_key: &'a str,
    pose: Mat4,
    anchor: Vec3,
    socket: u32,
    root: Option<usize>,
}

#[derive(Default)]
pub(super) struct BrowserPose {
    key: Option<(String, u32, f32, u64)>,
    resolved: Option<(Mat4, ra2_formats::assembly::ResolvedComponent)>,
}

fn subject<'a>(
    editor: &'a Editor,
    catalog: &'a Catalog,
    view: &'a View,
    browser: &'a mut BrowserPose,
) -> Option<Subject<'a>> {
    let (definition, model_key, model, pose, socket, root) = if let Some(key) = &editor.pending {
        if editor.ghost_pick.as_ref()?.component != 0 {
            return None;
        }
        let ghost = editor.ghost_model.as_ref()?;
        (
            key.as_str(),
            ghost.key.as_str(),
            &ghost.model,
            editor.ghost_pose?,
            editor.selected_socket,
            editor.moving,
        )
    } else if let Some(index) = editor.selected {
        let part = editor.document.robot.components.get(index)?;
        if part.parent != Some(0) {
            return None;
        }
        let installed = view.assembly.as_ref()?.parts.get(index)?;
        let asset = catalog
            .components
            .get(&ra2_formats::components::normalize(&part.definition))?;
        (
            asset.key.as_str(),
            installed.model.as_str(),
            view.models.get(&installed.model)?,
            installed.transform,
            part.own_mount,
            Some(index),
        )
    } else if editor.catalog_selection {
        let key = (
            &editor.component,
            editor.selected_socket,
            editor.attach_angle,
            editor.document.revision,
        );
        if !browser
            .key
            .as_ref()
            .is_some_and(|(k, s, a, r)| (k, *s, *a, *r) == key)
        {
            browser.resolved = placement::catalog_floor_pose(editor, catalog);
            browser.key = Some((key.0.clone(), key.1, key.2, key.3));
        }
        let (pose, resolved) = browser.resolved.as_ref()?;
        (
            editor.component.as_str(),
            resolved.key.as_str(),
            &resolved.model,
            *pose,
            editor.selected_socket,
            None,
        )
    } else {
        return None;
    };
    let asset = catalog.components.get(definition)?;
    let mount = placement::selected_socket(model, socket)?;
    if !placement::compatible(mount.properties.get("attach")?, "Base_M") {
        return None;
    }
    let frame = pose * mount.transform;
    (frame.z_axis.y.abs() >= 0.999).then_some(Subject {
        asset,
        model_key,
        model,
        pose,
        anchor: frame.w_axis.truncate(),
        socket,
        root,
    })
}

impl Scene {
    fn capture(editor: &Editor, catalog: &Catalog, view: &View, subject: &Subject) -> Option<Self> {
        let assembly = view.assembly.as_ref()?;
        let relative = Mat4::from_translation(-subject.anchor) * subject.pose;
        let mut moving = vec![Moving::new(
            subject.model.clone(),
            relative,
            subject.asset,
            view.collisions
                .get(subject.model_key)
                .or_else(|| catalog.collisions.get(subject.model_key)),
        )];
        let root_inverse = if let Some(index) = subject.root {
            Some(assembly.parts.get(index)?.transform.inverse())
        } else {
            None
        };
        let mut fixed = Vec::new();
        for p in assembly
            .parts
            .iter()
            .filter(|p| p.visible && p.component > 0 && Some(p.component) != subject.root)
        {
            let proxies = view.collisions.get(&p.model)?;
            if subject
                .root
                .is_some_and(|i| editor.subtree_contains(i, p.component))
            {
                let key = ra2_formats::components::normalize(
                    &editor.document.robot.components[p.component].definition,
                );
                moving.push(Moving::new(
                    view.models.get(&p.model)?.clone(),
                    relative * root_inverse? * p.transform,
                    catalog.components.get(&key)?,
                    Some(proxies),
                ));
            } else {
                fixed.extend(proxies.iter().map(|(_, c)| (p.transform, c.clone())));
            }
        }
        Some(Self {
            chassis: view.models.get("@chassis")?.clone(),
            height: editor.document.robot.chassis.height,
            moving,
            fixed,
        })
    }

    fn space(&self) -> Option<pockets::Space> {
        let mut floor = Vec::new();
        let mut walls = Vec::new();
        let shell = self.chassis.objects.first()?;
        let mut low = f32::INFINITY;
        let points: Vec<_> = shell.positions().inspect(|p| low = low.min(p.y)).collect();
        for f in &shell.faces {
            let tri = f.vertices.map(|i| points[i]);
            if tri.iter().all(|p| (p.y - low).abs() < 0.0001) {
                floor.push(tri.map(|p| p.xz()));
            }
            walls.push(Proxy::triangle(tri));
        }
        if floor.is_empty() {
            return None;
        }
        let proxy = |c: &Collider, m| c.raw.as_convex_polyhedron().map(|h| Proxy::from_hull(h, m));
        let obstacles = self
            .fixed
            .iter()
            .map(|(m, c)| proxy(c, *m))
            .collect::<Option<Vec<_>>>()?;
        let (mut bottom, mut top) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut volumes = Vec::new();
        for part in &self.moving {
            if part.enclosed {
                let board = Proxy::enclosure(&part.model, part.transform)?;
                volumes.extend(walls.iter().map(|w| Volume::panel_cut(w, &board)));
            }
            if part.internal {
                for p in part
                    .model
                    .objects
                    .iter()
                    .filter(|o| o.visible)
                    .flat_map(|o| o.positions())
                {
                    let p = part.transform.transform_point3(p);
                    bottom = bottom.max(-placement::FIT_TOLERANCE - p.y);
                    top = top.min(self.height + placement::FIT_TOLERANCE - p.y);
                }
            }
            let proxies = part
                .proxies
                .clone()
                .unwrap_or_else(|| arena_runtime::robot::collision_parts(&part.model));
            for (name, shape) in proxies {
                let mover = proxy(&shape, part.transform)?;
                if !part.through_hull && !part.passthru.contains(&name) {
                    volumes.extend(walls.iter().map(|w| Volume::between(w, &mover)));
                }
                volumes.extend(obstacles.iter().map(|o| Volume::between(o, &mover)));
            }
        }
        Some(pockets::Space {
            floor,
            volumes,
            bottom,
            top,
        })
    }

    fn build(self) -> Option<Map> {
        let space = self.space()?;
        let root = self.moving.first()?;
        let root_model = &root.model;
        let root_pose = root.transform;
        let shell = self.chassis.objects.first()?;
        let mut map = Map::new(&space.floor, space.volumes, space.bottom..=space.top);
        if let Some(center) = Center::from_model(root_model, root_pose) {
            let interior = Interior::new(shell);
            if root.enclosed {
                map.constrain_placement(&interior, &center, std::iter::empty());
            } else {
                map.constrain_placement(
                    &interior,
                    &center,
                    Surface::panel(shell).contacts(&Surface::model(root_model, root_pose)),
                );
            }
            for part in self.moving.iter().skip(1).filter(|part| part.enclosed) {
                let center = Center::from_model(&part.model, part.transform)?;
                map.constrain_placement(&interior, &center, std::iter::empty());
            }
        }
        Some(map)
    }
}

#[derive(Component)]
pub(super) struct Sheet;
#[derive(Resource)]
pub(super) struct Overlay {
    texture: Handle<Image>,
    pub anchor: Option<Vec3>,
    pub inspecting: bool,
    pub revision: u64,
    area: Rect,
}

impl Overlay {
    /// Bounds and texels of the plane currently visible in the workshop.
    pub fn slice<'a>(&self, images: &'a Assets<Image>) -> Option<(Rect, &'a Image)> {
        self.anchor?;
        Some((self.area, images.get(&self.texture)?))
    }
}
#[derive(PartialEq, Clone)]
struct LayoutKey {
    revision: u64,
    model: String,
    socket: u32,
    moving: Option<usize>,
    orientation: Mat3,
}
#[derive(Resource, Default)]
pub(super) struct Cache {
    key: Option<LayoutKey>,
    task: Option<Task<Option<Map>>>,
    map: Option<Map>,
    height: Option<f32>,
    mask: Vec<u8>,
}
impl Cache {
    /// Keep a real green texel from every occupied tile, including one-pixel
    /// islands. Seed Ctrl+A with the exact displayed slice before changing pose.
    fn green_samples(&self, editor: &Editor, catalog: &Catalog, view: &View) -> Vec<Vec3> {
        let (Some(key), Some(height), Some(map)) = (&self.key, self.height, &self.map) else {
            return vec![];
        };
        let mut browser = BrowserPose::default();
        let Some(s) = subject(editor, catalog, view, &mut browser) else {
            return vec![];
        };
        if key.revision != editor.document.revision
            || key.model != s.model_key
            || key.socket != s.socket
            || key.moving != s.root
            || !key.orientation.abs_diff_eq(Mat3::from_mat4(s.pose), 1e-5)
            || (height - s.anchor.y).abs() > 1e-5
        {
            return vec![];
        }
        const TILE: usize = 16;
        const SIDE: usize = N.div_ceil(TILE);
        let mut tiles = vec![None; SIDE * SIDE];
        for (i, &flag) in self.mask.iter().enumerate() {
            if flag != 1 {
                continue;
            }
            let (x, z) = (i % N, i / N);
            let at = Vec2::new(x as f32 + 0.5, z as f32 + 0.5);
            let score = (Vec2::new((x % TILE) as f32 + 0.5, (z % TILE) as f32 + 0.5)
                - TILE as f32 * 0.5)
                .length_squared();
            let slot = &mut tiles[(z / TILE) * SIDE + x / TILE];
            if slot.is_none_or(|(best, _)| score < best) {
                let p = map.area.min + map.area.size() * at / N as f32;
                *slot = Some((score, Vec3::new(p.x, height, p.y)));
            }
        }
        tiles.into_iter().flatten().map(|(_, p)| p).collect()
    }
}

pub(super) fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut image = Image::new_fill(
        Extent3d {
            width: N as u32,
            height: N as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::linear();
    let texture = images.add(image);
    commands.spawn((
        Name::new("Mount clearance plane"),
        Sheet,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(1., 1.))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(texture.clone()),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            ..default()
        })),
        NotShadowCaster,
        RenderLayers::layer(11),
        Visibility::Hidden,
    ));
    commands.insert_resource(Overlay {
        texture,
        anchor: None,
        inspecting: false,
        revision: 0,
        area: Rect::default(),
    });
}

pub(super) fn update(
    editor: Res<Editor>,
    catalog: Res<Catalog>,
    view: Res<View>,
    nav: Res<Navigation>,
    keys: Res<ButtonInput<KeyCode>>,
    mut cache: ResMut<Cache>,
    mut browser: Local<BrowserPose>,
    mut overlay: ResMut<Overlay>,
    mut sheet: Single<(&mut Transform, &mut Visibility), With<Sheet>>,
    mut images: ResMut<Assets<Image>>,
) {
    let (transform, visibility) = &mut *sheet;
    let active =
        nav.page == Page::Workshop && editor.mode == Mode::Components && editor.dialog.is_none();
    if !active && cache.key.is_some() {
        *cache = Cache::default();
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
        && !keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let inspecting = active && (editor.show_fit_areas || ctrl);
    let selected = inspecting
        .then(|| subject(&editor, &catalog, &view, &mut browser))
        .flatten();
    overlay.inspecting = selected.is_some();
    let anchor = (|| {
        let target = selected?;
        let anchor = target.anchor;
        let key = LayoutKey {
            revision: editor.document.revision,
            model: target.model_key.to_string(),
            socket: target.socket,
            moving: target.root,
            orientation: Mat3::from_mat4(target.pose),
        };
        if let Some(result) = cache.task.as_mut().and_then(check_ready) {
            cache.map = result;
            cache.task = None;
        }
        if cache.key.as_ref() != Some(&key) {
            // Coalesce rapid rotation/selection changes into the latest orientation.
            if cache.task.is_some() {
                return None;
            }
            let scene = Scene::capture(&editor, &catalog, &view, &target)?;
            cache.task = Some(AsyncComputeTaskPool::get().spawn(async move { scene.build() }));
            cache.key = Some(key);
            cache.map = None;
            cache.height = None;
            cache.mask.clear();
        }
        let map = cache.map.as_ref()?;
        if cache.height != Some(anchor.y) {
            let area = map.area;
            let mask = map.mask(anchor.y);
            if mask != cache.mask {
                Map::paint(&mask, images.get_mut(&overlay.texture)?.data.as_mut()?);
                cache.mask = mask;
                overlay.area = area;
                overlay.revision += 1;
            }
            transform.translation = Vec3::new(area.center().x, anchor.y, area.center().y);
            transform.scale = Vec3::new(area.width(), 1., area.height());
            cache.height = Some(anchor.y);
        }
        Some(anchor)
    })();
    visibility.set_if_neq(if anchor.is_some() {
        Visibility::Visible
    } else {
        Visibility::Hidden
    });
    if overlay.anchor != anchor {
        overlay.anchor = anchor;
    }
}
