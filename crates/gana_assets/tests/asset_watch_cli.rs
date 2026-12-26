use gana_assets::AssetRegistry;

#[test]
fn watch_reports_limits_without_modifying_files() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-watch-cli-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let model = root.join("model.obj");
    std::fs::write(&model, b"model data").unwrap();
    let mut registry = AssetRegistry::default();
    registry.register("model.obj").unwrap();
    let registry_path = root.join("registry.txt");
    let encoded = registry.encode().unwrap();
    std::fs::write(&registry_path, &encoded).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_gana_asset_watch"))
        .arg(&root)
        .arg(&registry_path)
        .args(["100", "--interval-ms", "50", "--content-bytes", "2"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(report["issues"][0]["kind"].as_str(), Some("too_large"));
    assert_eq!(report["issues"][0]["path"].as_str(), Some("model.obj"));
    assert_eq!(report["changed"].len(), 0);
    assert_eq!(std::fs::read(&model).unwrap(), b"model data");
    assert_eq!(std::fs::read_to_string(&registry_path).unwrap(), encoded);
    let invalid = std::process::Command::new(env!("CARGO_BIN_EXE_gana_asset_watch"))
        .arg(&root)
        .arg(&registry_path)
        .args(["100", "--content-bytes", "0"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    std::fs::remove_dir_all(root).unwrap();
}
