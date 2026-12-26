//! Exercise the player as a relocated executable, without an editor.
use gana_core::{scene_io, Scene};
use std::{
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn relocated_player_loads_package_and_rejects_invalid_sidecars() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "gana-player-package-{}-{nonce}",
        std::process::id()
    )));
    let bin = scratch.0.join("bin");
    let assets = scratch.0.join("assets");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir(&assets).unwrap();
    let original = PathBuf::from(env!("CARGO_BIN_EXE_gana_player"));
    let player = bin.join(original.file_name().unwrap());
    std::fs::copy(&original, &player).unwrap();
    let scene = assets.join("main.gana-scene");
    std::fs::write(&scene, scene_io::encode(&Scene::default()).unwrap()).unwrap();
    let output = Command::new(&player)
        .args(["--headless-ticks", "3"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("3 ticks"));
    std::fs::write(assets.join("main.gana-hlod"), "invalid HLOD").unwrap();
    let output = Command::new(&player)
        .args(["--headless-ticks", "1"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!output.stderr.is_empty());
}
