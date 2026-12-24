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
    for args in [
        vec!["--verify-repeat", "--verify-repeat"],
        vec!["10000001"],
        vec!["invalid"],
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
