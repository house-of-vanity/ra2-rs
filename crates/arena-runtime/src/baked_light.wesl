import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::{lights, view},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    shadows::fetch_directional_shadow,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var light_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var light_map_sampler: sampler;

// About 85% in sRGB, which is what a robot's shadow leaves of the brightness in the original.
const SHADOW: f32 = 0.69;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    var color = alpha_discard(
        pbr.material.flags,
        pbr.material.alpha_cutoff,
        pbr.material.base_color,
    );

    @if(VERTEX_UVS_B)
    color = vec4(color.rgb * textureSample(light_map, light_map_sampler, in.uv_b).rgb, color.a);

    let to_view_z = vec4(
        view.view_from_world[0].z,
        view.view_from_world[1].z,
        view.view_from_world[2].z,
        view.view_from_world[3].z,
    );
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let light = &lights.directional_lights[i];
        // Only `robot_shadow` has no color. The sun's shadow map also holds the walls.
        if all((*light).color.rgb == vec3(0.0))
            && ((*light).flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
            && dot(pbr.world_normal, (*light).direction_to_light) > 0.0 {
            let lit = fetch_directional_shadow(
                i,
                in.world_position,
                pbr.world_normal,
                dot(to_view_z, in.world_position),
                in.position.xy,
            );
            color = vec4(color.rgb * mix(SHADOW, 1.0, lit), color.a);
        }
    }

    pbr.material.base_color = color;
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, color);
    return out;
}
