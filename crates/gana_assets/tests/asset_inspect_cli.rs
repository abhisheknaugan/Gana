use std::{path::Path, process::Command};

#[test]
fn inspect_static_models_and_convert_without_writing_products() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_asset_inspect"));
    for name in ["pyramid.gltf", "courtyard.obj"] {
        let result = run()
            .arg(root.join(name))
            .arg("--convert")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(output.contains("external dependencies"));
        assert!(output.contains("Converted mesh"));
        assert!(output.contains("triangles"));
    }
    assert!(!run()
        .arg(root.join("unsupported.fbx"))
        .output()
        .unwrap()
        .status
        .success());
    assert!(!run()
        .arg(root.join("pyramid.gltf"))
        .arg("--unknown")
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn missing_dependency_is_reported_and_fails_without_creating_products() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-asset-inspect-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("missing.gltf");
    std::fs::write(
        &source,
        r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"missing.bin","byteLength":4}]}"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gana_asset_inspect"))
        .arg(&source)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("missing.bin: unavailable"));
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    std::fs::remove_dir_all(root).unwrap();
}
