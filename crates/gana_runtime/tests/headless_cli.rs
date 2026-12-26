use gana_core::{scene_io, Scene};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn headless_cli_verifies_repeat_and_rejects_invalid_arguments() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-headless-cli-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let scene = root.join("scene.gana-scene");
    std::fs::write(&scene, scene_io::encode(&Scene::default()).unwrap()).unwrap();
    let binary = env!("CARGO_BIN_EXE_gana_headless");
    let output = Command::new(binary)
        .arg(&scene)
        .args(["120", "--verify-repeat"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Ticks: 120"));
    assert!(stdout.contains("Fingerprint:"));
    assert!(stdout.contains("Repeat verification: passed"));
    let json_output = Command::new(binary)
        .arg(&scene)
        .args(["120", "--verify-repeat", "--json"])
        .output()
        .unwrap();
    assert!(json_output.status.success());
    let report = json::parse(std::str::from_utf8(&json_output.stdout).unwrap()).unwrap();
    assert_eq!(report["ticks"].as_u64(), Some(120));
    assert_eq!(report["repeat_verified"].as_bool(), Some(true));
    assert_eq!(report["final_position"].len(), 3);
    let fingerprint = report["fingerprint"].as_str().unwrap();
    let verified = Command::new(binary)
        .arg(&scene)
        .args(["120", "--expect-fingerprint", fingerprint, "--json"])
        .output()
        .unwrap();
    assert!(verified.status.success());
    let verified = json::parse(std::str::from_utf8(&verified.stdout).unwrap()).unwrap();
    assert_eq!(verified["fingerprint_verified"].as_bool(), Some(true));
    let mismatch = Command::new(binary)
        .arg(&scene)
        .args(["120", "--expect-fingerprint", "0000000000000000"])
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("Fingerprint mismatch"));
    for args in [
        vec!["--verify-repeat", "--verify-repeat"],
        vec!["10000001"],
        vec!["invalid"],
        vec!["--expect-fingerprint", "bad"],
        vec!["--json", "--json"],
    ] {
        assert!(!Command::new(binary)
            .arg(&scene)
            .args(args)
            .output()
            .unwrap()
            .status
            .success());
    }
    std::fs::remove_file(scene).unwrap();
    std::fs::remove_dir(root).unwrap();
}
