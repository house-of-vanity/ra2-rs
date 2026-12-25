//! Synthetic fixtures: no proprietary game assets needed for the default test suite.
use arena_core::{CollisionGeometry, Vec3};
use ra2_formats::{GmfDecoder, ModelDecoder};

fn int(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_le_bytes());
}
fn float(out: &mut Vec<u8>, n: f32) {
    out.extend(n.to_le_bytes());
}
fn string(out: &mut Vec<u8>, s: &str) {
    int(out, s.len() as u32 + 1);
    out.extend(s.bytes());
    out.push(0);
}
fn chunk(id: u32, flags: u32, data: Vec<u8>) -> Vec<u8> {
    let mut out = vec![];
    int(&mut out, id);
    int(&mut out, flags);
    int(&mut out, data.len() as u32);
    out.extend(data);
    out
}
fn tm(name: &str) -> Vec<u8> {
    let mut out = vec![];
    string(&mut out, name);
    for f in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 3.0] {
        float(&mut out, f);
    }
    chunk(17, 2, out)
}
fn texture(file: &str, kind: u32, channel: u32) -> Vec<u8> {
    let mut out = vec![];
    for s in ["map", "Bitmap", file] {
        string(&mut out, s);
    }
    float(&mut out, 1.0);
    int(&mut out, kind);
    int(&mut out, 4);
    for f in [0.0, 0.0, 2.0, 3.0, 0.5, 0.0, 0.0, 0.0, 0.0] {
        float(&mut out, f);
    }
    int(&mut out, 1);
    float(&mut out, 0.0);
    for n in [0, 0, 0, channel, 0] {
        int(&mut out, n);
    }
    chunk(15, 4, out)
}
fn fixture() -> Vec<u8> {
    fixture_with(&[], false)
}
/// More textures for the material, as (file, slot, UV channel), and colors for the mesh.
fn fixture_with(textures: &[(&str, u32, u32)], colors: bool) -> Vec<u8> {
    let more_textures = textures;
    let mut out = b"GMI".to_vec();
    for n in [3, 1, 0, 15] {
        int(&mut out, n);
    }
    let mut scene = vec![];
    string(&mut scene, "fixture.max");
    for _ in 0..6 {
        int(&mut scene, 0);
    }
    out.extend(chunk(1, 2, scene));

    let texture_count = 1 + more_textures.len() as u32;
    let mut textures = vec![];
    int(&mut textures, texture_count);
    textures.extend(texture("fixture.bmp", 1, 1));
    for &(file, kind, channel) in more_textures {
        textures.extend(texture(file, kind, channel));
    }
    let mut material = vec![];
    int(&mut material, 0);
    string(&mut material, "test");
    string(&mut material, "Standard");
    for n in [0, 0x00ffffff, 0] {
        int(&mut material, n);
    }
    for _ in 0..4 {
        float(&mut material, 0.0);
    }
    int(&mut material, 12);
    float(&mut material, 0.0);
    float(&mut material, 0.0);
    int(&mut material, 0);
    int(&mut material, 1);
    int(&mut material, texture_count);
    material.extend(chunk(14, 2, textures));
    int(&mut material, 0);
    let mut materials = vec![];
    int(&mut materials, 1);
    materials.extend(chunk(8, 2, material));
    out.extend(chunk(7, 2, materials));

    let mut mesh = vec![];
    for n in [0, 3, 1, 3, if colors { 2 } else { 0 }, 0] {
        int(&mut mesh, n);
    }
    for f in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
        float(&mut mesh, f);
    }
    for n in [0, 1, 2, 0] {
        int(&mut mesh, n);
    }
    // A non-finite, unused W coordinate is present in shipped GMI files as well.
    for f in [0.0, 0.0, f32::NAN, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        float(&mut mesh, f);
    }
    for n in [0, 1, 2, 0] {
        int(&mut mesh, n);
    } // UV face + no additional channels
    if colors {
        for f in [1.0, 0.5, 0.0, 0.0, 0.0, 1.0] {
            float(&mut mesh, f);
        }
        for n in [1, 0, 0] {
            int(&mut mesh, n);
        }
    }
    for _ in 0..4 {
        for f in [0.0, 1.0, 0.0] {
            float(&mut mesh, f);
        }
    }
    int(&mut mesh, 1);
    let mut object = vec![];
    string(&mut object, "triangle");
    string(&mut object, "");
    object.push(0);
    object.extend(tm("triangle"));
    let mut mesh = chunk(16, 4, mesh);
    // Known exporter bug: declared record length is too short. Schema still ends exactly.
    let length = u32::from_le_bytes(mesh[8..12].try_into().unwrap());
    mesh[8..12].copy_from_slice(&(length - 7).to_le_bytes());
    object.extend(mesh);

    let mut attach = vec![];
    string(&mut attach, "Point01");
    attach.extend(tm("Point01"));
    string(&mut attach, "Type = Attach\nID = 1\nAttach = Axle_F\n");
    let mut body = vec![];
    string(&mut body, "triangle");
    for f in [2.0, 0.1, 0.8, 0.5] {
        float(&mut body, f);
    }
    int(&mut body, 0);
    int(&mut body, 1);
    string(&mut body, "(null)");
    body.extend([0, 0, 1]);
    string(&mut body, "(null)");
    body.extend(tm("triangle"));
    int(&mut body, 0);
    int(&mut body, 0);
    let mut bodies = vec![];
    int(&mut bodies, 1);
    bodies.extend(chunk(32, 4, body));
    let mut collection = vec![];
    string(&mut collection, "bodies");
    int(&mut collection, 0);
    int(&mut collection, 0);
    collection.extend(chunk(33, 2, bodies));
    let mut objects = vec![];
    int(&mut objects, 3);
    objects.extend(chunk(2, 4, object));
    objects.extend(chunk(21, 2, attach));
    objects.extend(chunk(31, 4, collection));
    out.extend(chunk(18, 2, objects));
    out
}

#[test]
fn binary_geometry_transforms_uv_materials_physics_and_attachments() {
    let imported = GmfDecoder.decode(&fixture()).unwrap();
    let model = imported.model;
    let object = &model.objects[0];
    assert_eq!(object.vertices[2], Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(
        object.positions().next().unwrap(),
        Vec3::new(2.0, 0.0, -3.0)
    );
    assert_eq!(object.faces[0].uv, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    assert_eq!(
        model.materials[&0]
            .texture
            .as_ref()
            .unwrap()
            .scale
            .to_array(),
        [2.0, 3.0]
    );
    assert_eq!(model.bodies[0].mass, 2.0);
    assert_eq!(model.bodies[0].geometry, CollisionGeometry::Convex);
    assert_eq!(model.attachments[0].properties["attach"], "Axle_F");
    assert!(
        imported
            .report
            .warnings
            .iter()
            .any(|w| w.contains("consumed"))
    );
}

#[test]
fn every_truncated_prefix_fails_without_panicking() {
    let bytes = fixture_with(&[("light.bmp", 5, 2)], true);
    for end in 0..bytes.len() {
        assert!(
            GmfDecoder.decode(&bytes[..end]).is_err(),
            "Accepted prefix {end}"
        );
    }
}

#[test]
fn binary_light_maps_and_vertex_colors() {
    let decode = |textures: &[_], colors| {
        let bytes = fixture_with(textures, colors);
        GmfDecoder.decode(&bytes).unwrap().model
    };
    let model = decode(&[("light.bmp", 5, 2)], true);
    let map = model.materials[&0].light_map.as_ref().unwrap();
    assert_eq!((map.file.as_str(), map.channel), ("light.bmp", 2));
    assert_eq!(map.scale.to_array(), [2.0, 3.0]);
    let colors = model.objects[0].colors.as_ref().unwrap();
    assert_eq!(colors.vertices, [[1.0, 0.5, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(colors.faces, [[1, 0, 0]]);

    // The Octagon's crowd has the slot, but no file in it.
    for empty in ["", "(null)"] {
        let model = decode(&[(empty, 5, 1)], false);
        assert!(model.materials[&0].light_map.is_none());
        assert!(model.objects[0].colors.is_none());
    }
}

#[test]
fn ascii_light_maps_and_vertex_colors() {
    let decode = |file: &str| {
        let text = format!(
            "GMA
*GABRIEL_ASCIIEXPORT 3
*MATERIAL_LIST
{{
*MATERIAL
{{
*MATERIAL_REF_NO 0
*TEXTURE_LIST
{{
*TEXTURE
{{
*BITMAP {file}
*MAP_SELFILLUM
*UVW_U_OFFSET 0.25
*UVW_V_OFFSET 0.5
*UVW_U_TILING 2.0
*UVW_V_TILING 3.0
*BITMAP_MAP_CHANNEL 2
}}
}}
}}
}}
*OBJECT_LIST
{{
*GEOMOBJECT
{{
*NODE_NAME floor
*MESH
{{
*MESH_NUMVERTEX 3
*MESH_VERTEX_LIST
{{
*MESH_VERTEX 0 0 0 0
*MESH_VERTEX 1 1 0 0
*MESH_VERTEX 2 0 0 1
}}
*MESH_FACE_LIST
{{
*MESH_FACE 0 A: 0 B: 1 C: 2 *MESH_MTLID 0
}}
*MESH_CVERTLIST
{{
*MESH_VERTCOL 0 1.0 0.5 0.0
*MESH_VERTCOL 1 0.0 0.0 1.0
}}
*MESH_CFACELIST
{{
*MESH_CFACE 0 1 0 0
}}
}}
}}
}}
"
        );
        GmfDecoder.decode(text.as_bytes()).unwrap().model
    };
    let model = decode("Floor Light Map.bmp");
    let map = model.materials[&0].light_map.as_ref().unwrap();
    assert_eq!((map.file.as_str(), map.channel), ("Floor Light Map.bmp", 2));
    assert_eq!(map.offset.to_array(), [0.25, 0.5]);
    assert_eq!(map.scale.to_array(), [2.0, 3.0]);
    let colors = model.objects[0].colors.as_ref().unwrap();
    assert_eq!(colors.vertices, [[1.0, 0.5, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(colors.faces, [[1, 0, 0]]);
    assert!(decode("(null)").materials[&0].light_map.is_none());
}

#[test]
fn rejects_oversized_counts_and_nonfinite_positions() {
    let mut bytes = fixture();
    let signature = [16u32.to_le_bytes(), 4u32.to_le_bytes()].concat();
    let mesh = bytes.windows(8).position(|w| w == signature).unwrap();
    bytes[mesh + 16..mesh + 20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(GmfDecoder.decode(&bytes).unwrap_err().contains("count"));
    let mut bytes = fixture();
    bytes[mesh + 36..mesh + 40].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(
        GmfDecoder
            .decode(&bytes)
            .unwrap_err()
            .contains("Non-finite")
    );
}

#[test]
fn rejects_unknown_record_and_unsupported_version() {
    let mut bytes = fixture();
    bytes[3..7].copy_from_slice(&4u32.to_le_bytes());
    assert!(GmfDecoder.decode(&bytes).is_err());
    let mut bytes = fixture();
    let marker = [18u32.to_le_bytes(), 2u32.to_le_bytes()].concat();
    let list = bytes.windows(8).position(|w| w == marker).unwrap();
    bytes[list + 16..list + 20].copy_from_slice(&999u32.to_le_bytes());
    assert!(
        GmfDecoder
            .decode(&bytes)
            .unwrap_err()
            .contains("Unsupported object record 999")
    );
}
