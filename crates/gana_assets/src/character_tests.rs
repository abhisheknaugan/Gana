use super::*;

#[test]
fn imports_skinned_triangle_with_joint_mapping() {
    let doc = json::parse(
        r#"{
      "nodes":[{"name":"root"},{"mesh":0,"skin":0}],"skins":[{"joints":[0]}],
      "meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}]}],
      "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},
        {"buffer":0,"byteOffset":36,"byteLength":12},{"buffer":0,"byteOffset":48,"byteLength":48}],
      "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
        {"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
        {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"}]
    }"#,
    )
    .unwrap();
    let mut bytes: Vec<u8> = [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    bytes.extend([0; 12]);
    for _ in 0..3 {
        for f in [1_f32, 0., 0., 0.] {
            bytes.extend(f.to_le_bytes());
        }
    }
    let result = character(
        &doc,
        &[bytes],
        1,
        "triangle".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(result.weights.len(), 3);
    assert_eq!(
        result.weights[0].influences().collect::<Vec<_>>(),
        [(0, 1.)]
    );
}
