//! Arena surfaces with their light already in the model: a light map, vertex colors, or both.
//! The original draws them with lighting off, so no lamp reaches them. Only robots shade them.
use bevy::{
    asset::embedded_asset,
    camera::visibility::RenderLayers,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};

type BakedMaterial = ExtendedMaterial<StandardMaterial, BakedLight>;

/// Marks a mesh whose light is baked. The light map is read with the second UV set.
#[derive(Component, Asset, AsBindGroup, TypePath, Clone, Debug)]
pub struct BakedLight {
    #[texture(100)]
    #[sampler(101)]
    pub light_map: Option<Handle<Image>>,
}

impl MaterialExtension for BakedLight {
    fn fragment_shader() -> ShaderRef {
        "embedded://arena_runtime/baked_light.wesl".into()
    }
}

pub struct BakedLightPlugin;
impl Plugin for BakedLightPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "baked_light.wesl");
        app.add_plugins(MaterialPlugin::<BakedMaterial>::default())
            .add_systems(PostUpdate, bake);
    }
}

/// A light that adds no light. The shader takes from it the shadows that fall on baked surfaces.
/// The arena's own meshes are not in `layer`, since their shadows are baked too.
pub fn robot_shadow(sun: Transform, layer: usize) -> impl Bundle {
    (
        DirectionalLight {
            illuminance: 0.0,
            shadow_maps_enabled: true,
            ..default()
        },
        sun,
        RenderLayers::layer(layer),
    )
}

fn bake(
    mut commands: Commands,
    parts: Query<(Entity, &BakedLight, &MeshMaterial3d<StandardMaterial>)>,
    standard: Res<Assets<StandardMaterial>>,
    mut baked: ResMut<Assets<BakedMaterial>>,
) {
    for (entity, light, material) in &parts {
        let Some(mut base) = standard.get(material).cloned() else {
            continue;
        };
        if base.base_color_texture.is_none() {
            // The material's own color is for lamps.
            base.base_color = Color::WHITE.with_alpha(base.base_color.alpha());
        }
        let material = baked.add(BakedMaterial {
            base,
            extension: light.clone(),
        });
        commands
            .entity(entity)
            .remove::<(BakedLight, MeshMaterial3d<StandardMaterial>)>()
            .insert(MeshMaterial3d(material));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_baked_mesh_leaves_the_lamps_and_keeps_its_transparency() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<BakedMaterial>>()
            .add_systems(PostUpdate, bake);
        let glass = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: Color::srgba(0.2, 0.4, 0.6, 0.5),
                alpha_mode: AlphaMode::Blend,
                ..default()
            });
        let light = BakedLight { light_map: None };
        let mesh = app.world_mut().spawn((light, MeshMaterial3d(glass))).id();
        app.update();
        let mesh = app.world().entity(mesh);
        assert!(!mesh.contains::<MeshMaterial3d<StandardMaterial>>());
        let material = mesh.get::<MeshMaterial3d<BakedMaterial>>().unwrap();
        let base = &app
            .world()
            .resource::<Assets<BakedMaterial>>()
            .get(material)
            .unwrap()
            .base;
        assert_eq!(base.base_color, Color::WHITE.with_alpha(0.5));
        assert_eq!(base.alpha_mode, AlphaMode::Blend);
    }
}
