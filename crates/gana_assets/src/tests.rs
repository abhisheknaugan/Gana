use super::*;
use gana_core::{scene_io, Material, Scene, SceneObject, Transform};

#[test]
fn imports_example_and_round_trips_scene() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
    let asset = import_gltf(&path).unwrap();
    assert_eq!(asset.mesh.vertices().len(), 5);
    assert_eq!(asset.mesh.triangles().len(), 6);
    assert_eq!(asset.mesh.materials().len(), 1);
    assert_eq!(asset.mesh.materials()[0].base_color, [0.72, 0.24, 0.08, 1.]);
    assert_eq!(asset.mesh.materials()[0].roughness, 0.3);
    assert_eq!(asset.mesh.materials()[0].metallic, 0.65);
    assert_eq!(asset.mesh.triangle_materials(), &[0; 6]);
    assert!(asset.mesh.ray_hit([0., 3., 0.], [0., -1., 0.]).is_some());
    assert!(asset.mesh.ray_hit([5., 3., 0.], [0., -1., 0.]).is_none());
    let mut scene = Scene::default();
    let id = scene.add_asset(asset).unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(id),
        material: Some(Material::default()),
        name: "Pyramid".into(),
        transform: Transform::default(),
    });
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
}

#[test]
fn imports_glb_with_node_transforms_and_strided_positions() {
    let mut bin = Vec::new();
    for v in [[0_f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
        for x in v {
            bin.extend(x.to_le_bytes());
        }
        bin.extend(0_u32.to_le_bytes());
    }
    for i in [0_u16, 1, 2] {
        bin.extend(i.to_le_bytes());
    }
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"translation":[2,0,0],"children":[1]},{"mesh":0,"scale":[2,2,2]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"buffers":[{"byteLength":54}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":48,"byteStride":16},{"buffer":0,"byteOffset":48,"byteLength":6}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#;
    let mut json = json.as_bytes().to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut glb = Vec::new();
    glb.extend(b"glTF");
    glb.extend(2_u32.to_le_bytes());
    glb.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    glb.extend((json.len() as u32).to_le_bytes());
    glb.extend(0x4e4f534a_u32.to_le_bytes());
    glb.extend(json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004e4942_u32.to_le_bytes());
    glb.extend(bin);
    let (json, bin) = unpack_glb(&glb).unwrap();
    let doc = parse_json(json).unwrap();
    let buffers = load_buffers(&doc, bin, Path::new(".")).unwrap();
    let asset = convert(&doc, &buffers, "Triangle".into()).unwrap();
    assert_eq!(
        asset.mesh.vertices(),
        &[[2., 0., 0.], [4., 0., 0.], [2., 2., 0.]]
    );
    assert_eq!(asset.mesh.triangles(), &[[0, 1, 2]]);
    assert!(unpack_glb(&glb[..glb.len() - 1]).is_err());
}

#[test]
fn rejects_bad_inputs() {
    assert!(base64("abc").is_err());
    assert_eq!(base64("AQIDBA==").unwrap(), vec![1, 2, 3, 4]);
    assert!(external_buffer(Path::new("."), "../secret.bin").is_err());
    assert!(parse_json(&[b'['; 65]).is_err());
    let doc = parse_json(
        br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#,
    )
    .unwrap();
    assert!(convert(&doc, &[], "Test".into()).is_err());
}
