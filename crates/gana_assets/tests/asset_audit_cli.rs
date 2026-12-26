use std::{path::Path, process::Command};

#[test]
fn folder_audit_reports_valid_and_broken_sources_without_writing() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-audit-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/texture-test.jpg");
    std::fs::copy(fixture, root.join("valid.jpg")).unwrap();
    std::fs::write(root.join("broken.wav"), b"not audio").unwrap();
    std::fs::write(root.join("ignored.txt"), b"ignored").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"))
        .arg(&root)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let report = json::parse(std::str::from_utf8(&result.stdout).unwrap()).unwrap();
    assert_eq!(report["version"], 1);
    assert_eq!(report["sources"], 2);
    assert_eq!(report["failures"], 1);
    assert_eq!(report["entries"][0]["path"], "broken.wav");
    assert!(report["entries"][0]["error"].is_string());
    assert_eq!(report["entries"][1]["details"]["width"], 2);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 3);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn folder_audit_rejects_invalid_arguments() {
    let result = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"))
        .args([".", "--unknown"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
}

#[test]
fn character_audit_checks_each_skinned_node_without_writing() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "gana-character-audit-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("character.gltf");
    let doc = r#"{
      "asset":{"version":"2.0"}, "scene":0,"scenes":[{"nodes":[0,1,2]}],
      "nodes":[{"name":"joint"},{"name":"valid","mesh":0,"skin":0},{"name":"broken","mesh":0,"skin":99}],
      "skins":[{"joints":[0]}],
      "meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}]}],
      "buffers":[{"uri":"mesh.bin","byteLength":96}],
      "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":12},{"buffer":0,"byteOffset":48,"byteLength":48}],
      "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},{"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"}]
    }"#;
    std::fs::write(&source, doc).unwrap();
    let mut bytes: Vec<_> = [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    bytes.extend([0; 12]);
    for _ in 0..3 {
        for f in [1_f32, 0., 0., 0.] {
            bytes.extend(f.to_le_bytes());
        }
    }
    std::fs::write(root.join("mesh.bin"), bytes).unwrap();
    let nodes = gana_assets::audit_gltf_characters(&source).unwrap();
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].result.as_ref().unwrap().joints, 1);
    assert_eq!(nodes[0].result.as_ref().unwrap().triangles, 1);
    assert!(nodes[1].result.is_err());
    let result = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"))
        .arg(&root)
        .args(["--characters", "--json"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let report = json::parse(std::str::from_utf8(&result.stdout).unwrap()).unwrap();
    assert_eq!(
        report["entries"][0]["characters"][0]["summary"]["vertices"],
        3
    );
    assert!(report["entries"][0]["characters"][1]["error"].is_string());
    assert_eq!(
        report["entries"][0]["characters"][0]["summary"]["bounds"]["max"][1].as_f64(),
        Some(1.)
    );
    assert_eq!(std::fs::read_to_string(&source).unwrap(), doc);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    std::fs::write(&source, doc.replace("\"skin\":99", "\"skin\":0")).unwrap();
    let valid = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"))
        .arg(&root)
        .args(["--characters", "--json"])
        .output()
        .unwrap();
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stdout)
    );
    let valid = json::parse(std::str::from_utf8(&valid.stdout).unwrap()).unwrap();
    assert_eq!(valid["entries"][0]["characters"][1]["summary"]["joints"], 1);
    let mixed = doc
        .replace("\"skin\":99", "\"skin\":0")
        .replace("[0,1,2]", "[0,1,2,3,4]")
        .replace(
            "{\"name\":\"broken\",\"mesh\":0,\"skin\":0}",
            "{\"name\":\"broken\",\"mesh\":0,\"skin\":0},{\"mesh\":0},{\"mesh\":99}",
        );
    std::fs::write(&source, mixed).unwrap();
    let mixed = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"))
        .arg(&root)
        .args(["--characters", "--json"])
        .output()
        .unwrap();
    assert_eq!(mixed.status.code(), Some(1));
    let mixed = json::parse(std::str::from_utf8(&mixed.stdout).unwrap()).unwrap();
    assert_eq!(
        mixed["entries"][0]["static_nodes"][0]["summary"]["triangles"],
        1
    );
    assert!(mixed["entries"][0]["static_nodes"][1]["error"].is_string());
    assert_eq!(
        mixed["entries"][0]["static_nodes"][0]["summary"]["bounds"]["max"][0].as_f64(),
        Some(1.)
    );
    std::fs::remove_file(source).unwrap();
    std::fs::remove_file(root.join("mesh.bin")).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
fn strict_mode_fails_on_advisory_static_import_notices() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-audit-strict-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
    let mut doc = json::parse(&std::fs::read_to_string(fixture).unwrap()).unwrap();
    doc["animations"] = json::array![json::object! { name: "Example" }];
    std::fs::write(root.join("animated.gltf"), doc.dump()).unwrap();
    let run = |strict| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gana_asset_audit"));
        command.arg(&root).arg("--json");
        if strict {
            command.arg("--strict");
        }
        command.output().unwrap()
    };
    let normal = run(false);
    assert!(
        normal.status.success(),
        "{}",
        String::from_utf8_lossy(&normal.stdout)
    );
    let strict = run(true);
    assert_eq!(strict.status.code(), Some(1));
    let report = json::parse(std::str::from_utf8(&strict.stdout).unwrap()).unwrap();
    assert_eq!(report["failures"], 0);
    assert!(report["notices"].as_usize().unwrap() > 0);
    std::fs::remove_dir_all(root).unwrap();
}
