use arena_core::{Material, Model};
use arena_runtime::{
    content::{TextureBytes, TextureSource},
    render::*,
};
use bevy::prelude::*;
use std::collections::BTreeMap;

struct NoTextures;
impl TextureSource for NoTextures {
    fn read(&self, _: &str) -> Result<TextureBytes, String> {
        Err("No texture expected".into())
    }
}

fn plain_material() -> Material {
    Material {
        name: "test".into(),
        color: [1.0; 3],
        alpha: 1.0,
        two_sided: false,
        texture: None,
        opacity_texture: None,
        submaterials: BTreeMap::new(),
    }
}

#[test]
fn model_instances_share_gpu_assets_and_have_visible_transform_roots() {
    let model = Model {
        materials: BTreeMap::from([(0, plain_material())]),
        objects: vec![arena_core::Object {
            name: "part".into(),
            visible: true,
            double_sided: false,
            parent: None,
            transform: Mat4::from_translation(Vec3::X),
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            faces: vec![arena_core::Face {
                vertices: [0, 1, 2],
                material: 0,
                uv: [[0.0; 2]; 3],
                normals: [Vec3::Y; 3],
            }],
            material: 0,
            uv_channels: BTreeMap::new(),
        }],
        ..Default::default()
    };
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut images = Assets::default();
    let prepared = prepare_model(
        &model,
        &NoTextures,
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut meshes,
        &mut materials,
        &mut images,
    )
    .unwrap();
    assert_eq!(meshes.len(), 1);
    assert_eq!(materials.len(), 1);
    let mut world = World::new();
    let first = prepared.spawn(&mut world.commands(), "first", Transform::default());
    let second = prepared.spawn(
        &mut world.commands(),
        "second",
        Transform::from_xyz(10.0, 0.0, 0.0),
    );
    world.flush();
    assert!(world.get::<Visibility>(first).is_some());
    assert!(world.get::<Visibility>(second).is_some());
    let handles: Vec<_> = world
        .query::<&Mesh3d>()
        .iter(&world)
        .map(|h| h.0.id())
        .collect();
    assert_eq!(handles.len(), 2);
    assert_eq!(handles[0], handles[1]);
    assert_eq!(meshes.len(), 1);
}

#[test]
fn a_double_sided_object_is_not_culled_and_leaves_its_material_alone() {
    let object = |double_sided| arena_core::Object {
        name: "fence".into(),
        visible: true,
        double_sided,
        parent: None,
        transform: Mat4::IDENTITY,
        vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
        faces: vec![arena_core::Face {
            vertices: [0, 1, 2],
            material: 0,
            uv: [[0.0; 2]; 3],
            normals: [Vec3::Y; 3],
        }],
        material: 0,
        uv_channels: BTreeMap::new(),
    };
    let model = Model {
        materials: BTreeMap::from([(0, plain_material())]),
        objects: vec![object(false), object(true), object(true)],
        ..Default::default()
    };
    let mut materials = Assets::default();
    let prepared = prepare_model(
        &model,
        &NoTextures,
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut Assets::default(),
        &mut materials,
        &mut Assets::default(),
    )
    .unwrap();
    let culled: Vec<_> = prepared
        .material_handles()
        .map(|handle| materials.get(handle).unwrap().cull_mode.is_some())
        .collect();
    assert_eq!(culled, [true, false, false]);
    assert_eq!(materials.len(), 2);
}

/// One row of dark metal with these alpha values.
struct PerforatedTexture(&'static [u8]);
impl TextureSource for PerforatedTexture {
    fn read(&self, _: &str) -> Result<TextureBytes, String> {
        let mut bytes = vec![0; 18];
        bytes[2] = 2;
        bytes[12] = self.0.len() as u8;
        bytes[14] = 1;
        bytes[16] = 32;
        bytes[17] = 8;
        bytes.extend(self.0.iter().flat_map(|&alpha| [64, 64, 64, alpha]));
        Ok(TextureBytes {
            key: "perforated-metal".into(),
            extension: "tga".into(),
            bytes,
        })
    }
}

fn perforated_material() -> Material {
    let map = arena_core::Texture {
        file: "sq_extender.tga".into(),
        scale: Vec2::ONE,
        offset: Vec2::ZERO,
        rotation: 0.0,
        channel: 1,
    };
    Material {
        name: "perforated metal".into(),
        texture: Some(map.clone()),
        opacity_texture: Some(map),
        ..plain_material()
    }
}

#[test]
fn a_wall_with_windows_is_solid_and_a_fence_is_not() {
    let solid = |material: &Material, alpha| {
        TextureCache::default().mostly_solid(
            &PerforatedTexture(alpha),
            material,
            &mut Assets::default(),
        )
    };
    let mask = perforated_material();
    assert!(solid(&mask, &[255, 255, 0]));
    assert!(!solid(&mask, &[255, 0, 0]));
    // A separate opacity map is glass, and a plain material has no holes to judge.
    let mut glass = mask.clone();
    glass.opacity_texture.as_mut().unwrap().file = "glass.tga".into();
    assert!(!solid(&glass, &[255, 255, 0]));
    assert!(!solid(&plain_material(), &[255, 255, 0]));
}

#[test]
fn shared_diffuse_opacity_map_preserves_solid_metal_and_real_holes() {
    let model = Model {
        materials: BTreeMap::from([(0, perforated_material())]),
        ..Default::default()
    };
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut images = Assets::default();
    prepare_model(
        &model,
        &PerforatedTexture(&[255, 0]),
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut meshes,
        &mut materials,
        &mut images,
    )
    .unwrap();
    let (_, material) = materials.iter().next().unwrap();
    assert!(matches!(material.alpha_mode,AlphaMode::Mask(cutoff) if cutoff==0.5));
    assert_eq!(
        material.base_color.alpha(),
        1.0,
        "Metal must not inherit the 18% fallback opacity"
    );
    let image = images
        .get(material.base_color_texture.as_ref().unwrap())
        .unwrap();
    let rgba = image
        .convert(bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb)
        .unwrap();
    let data = rgba.data.as_ref().unwrap();
    assert_eq!(data[3], 255);
    assert_eq!(data[7], 0);
}
