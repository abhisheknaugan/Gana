use super::*;

#[test]
fn imports_skinned_triangle_with_joint_mapping() {
    let doc = json::parse(
        r#"{
      "nodes":[{"name":"root"},{"mesh":0,"skin":0}],"skins":[{"joints":[0]}],
      "meshes":[{"weights":[0.25],"extras":{"targetNames":["smile"]},"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2},"targets":[{"POSITION":3}]}]}],
      "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},
        {"buffer":0,"byteOffset":36,"byteLength":12},{"buffer":0,"byteOffset":48,"byteLength":48},
        {"buffer":0,"byteOffset":96,"byteLength":36},{"buffer":0,"byteOffset":132,"byteLength":8},
        {"buffer":0,"byteOffset":140,"byteLength":8}],
      "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
        {"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
        {"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
        {"bufferView":3,"componentType":5126,"count":3,"type":"VEC3"},
        {"bufferView":4,"componentType":5126,"count":2,"type":"SCALAR"},
        {"bufferView":5,"componentType":5126,"count":2,"type":"SCALAR"}],
      "animations":[{"name":"smile","samplers":[{"input":4,"output":5}],
        "channels":[{"sampler":0,"target":{"node":1,"path":"weights"}}]}]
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
    for f in [0_f32, 0., 0., 0., 1., 0., 0., 0., 0., 0., 2., 0., 1.] {
        bytes.extend(f.to_le_bytes());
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
    assert_eq!(result.morph_targets[0].name, "smile");
    assert_eq!(result.morph_targets[0].deltas().len(), 1);
    assert_eq!(result.morph_weights, [0.25]);
    assert_eq!(result.morph_animations[0].sample(1.).unwrap(), [0.5]);
    assert_eq!(
        result.weights[0].influences().collect::<Vec<_>>(),
        [(0, 1.)]
    );
}
