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
