use arena_core::{Face, Material, Model, Object, UvChannel, VertexColors};
use arena_runtime::{
    baked_light::BakedLight,
    content::{TextureBytes, TextureSource},
    render::{RenderSettings, TextureCache, prepare_model},
};
use bevy::{mesh::VertexAttributeValues, prelude::*};
use std::collections::BTreeMap;

/// One white pixel for every file but "missing.bmp".
struct White;
impl TextureSource for White {
    fn read(&self, file: &str) -> Result<TextureBytes, String> {
        if file == "missing.bmp" {
            return Err("No such file".into());
        }
        let mut bytes = vec![0; 18];
        bytes[2] = 2;
        bytes[12] = 1;
        bytes[14] = 1;
        bytes[16] = 24;
        bytes.extend([255; 3]);
        Ok(TextureBytes {
            key: file.into(),
            extension: "tga".into(),
            bytes,
        })
    }
}

fn triangle(light_map: Option<&str>, colors: Option<VertexColors>) -> Model {
    let texture = |file: &str, channel| arena_core::Texture {
        file: file.into(),
        scale: Vec2::ONE,
        offset: Vec2::ZERO,
        rotation: 0.0,
        channel,
    };
    let channel = UvChannel {
        vertices: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        faces: vec![[2, 1, 0]],
    };
    Model {
        materials: BTreeMap::from([(
            0,
            Material {
                name: "floor".into(),
                color: [0.0, 0.0, 1.0],
                alpha: 1.0,
                two_sided: false,
                texture: None,
                opacity_texture: None,
                light_map: light_map.map(|file| texture(file, 2)),
                submaterials: BTreeMap::new(),
            },
        )]),
        objects: vec![Object {
            name: "floor".into(),
            visible: true,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            faces: vec![Face {
                vertices: [0, 1, 2],
                material: 0,
                uv: [[0.0; 2]; 3],
                normals: [Vec3::Y; 3],
            }],
            material: 0,
            uv_channels: BTreeMap::from([(2, channel)]),
            colors,
        }],
        ..Default::default()
    }
}

/// The mesh and the baked light that a model turns into.
fn spawn(model: &Model, settings: &RenderSettings) -> (Mesh, Option<BakedLight>) {
    let mut meshes = Assets::<Mesh>::default();
    let prepared = prepare_model(
        model,
        &White,
        settings,
        &mut TextureCache::default(),
        &mut meshes,
        &mut Assets::default(),
        &mut Assets::default(),
    )
    .unwrap();
    let mut world = World::new();
    prepared.spawn(&mut world.commands(), "arena", Transform::default());
    world.flush();
    let (mesh, light) = world
        .query::<(&Mesh3d, Option<&BakedLight>)>()
        .single(&world)
        .unwrap();
    (meshes.get(mesh).unwrap().clone(), light.cloned())
}

#[test]
fn a_light_map_uses_its_own_uv_channel() {
    let (mesh, light) = spawn(&triangle(Some("light.bmp"), None), &RenderSettings::arena());
    assert!(light.unwrap().light_map.is_some());
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else {
        panic!("no light map coordinates");
    };
    assert_eq!(uv[..], [[0.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
}

#[test]
fn vertex_colors_bake_a_mesh_without_a_light_map() {
    let colors = VertexColors {
        vertices: vec![[1.0; 3], [0.0, 1.0, 0.0]],
        faces: vec![[0, 1, 1]],
    };
    let (mesh, light) = spawn(&triangle(None, Some(colors)), &RenderSettings::arena());
    assert!(light.unwrap().light_map.is_none());
    let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("no vertex colors");
    };
    let green = [0.0, 1.0, 0.0, 1.0];
    assert_eq!(colors[..], [[1.0; 4], green, green]);
}

#[test]
fn lamps_light_everything_else() {
    let white = VertexColors {
        vertices: vec![[1.0; 3]],
        faces: vec![[0; 3]],
    };
    let cases = [
        (triangle(None, None), RenderSettings::arena()),
        // A light map that is not there must not leave the floor unlit.
        (triangle(Some("missing.bmp"), None), RenderSettings::arena()),
        // Robot parts are always lit.
        (
            triangle(Some("light.bmp"), Some(white)),
            RenderSettings::default(),
        ),
    ];
    for (model, settings) in cases {
        let (mesh, light) = spawn(&model, &settings);
        assert!(light.is_none());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_none());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
    }
}
