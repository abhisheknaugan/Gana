use gana_core::{scene_io, HeightField, Scene, TerrainAsset};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn scene_bundle_cli_validates_and_preserves_inputs() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-bundle-cli-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let input = root.join("input.gana-scene");
    let bundle = root.join("bundle");
    let output = root.join("output.gana-scene");
    let field = HeightField::flat(9, 9, 1., 3.).unwrap();
    let mesh = field.to_mesh().unwrap().content_id();
    let mut scene = Scene::default();
    scene
        .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
        .unwrap();
    let original = scene_io::encode(&scene).unwrap();
    std::fs::write(&input, &original).unwrap();
    let command = || Command::new(env!("CARGO_BIN_EXE_gana_scene_bundle"));
    assert!(command()
        .arg("pack")
        .arg(&input)
        .arg(&bundle)
        .output()
        .unwrap()
        .status
        .success());
    assert!(command()
        .arg("check")
        .arg(&bundle)
        .output()
        .unwrap()
        .status
        .success());
    let inventory = command().arg("inventory").arg(&bundle).output().unwrap();
    assert!(inventory.status.success());
    let report = String::from_utf8(inventory.stdout).unwrap();
    assert!(report.contains("Referenced terrain: 1 documents"));
    assert!(report.contains("Retained terrain: 0 documents"));
    let staged = command()
        .arg("check-staged")
        .arg(&bundle)
        .args(["1", "1000000"])
        .output()
        .unwrap();
    assert!(
        staged.status.success(),
        "{}",
        String::from_utf8_lossy(&staged.stderr)
    );
    assert!(String::from_utf8_lossy(&staged.stdout).contains("Staged bundle valid"));
    assert!(!command()
        .arg("check-staged")
        .arg(&bundle)
        .args(["1", "1"])
        .output()
        .unwrap()
        .status
        .success());
    let headless = |path: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_gana_headless"))
            .arg(path)
            .args(["10", "--verify-repeat"])
            .output()
            .unwrap()
    };
    let inline_run = headless(&input);
    let bundle_run = headless(&bundle);
    assert!(inline_run.status.success());
    assert!(
        bundle_run.status.success(),
        "{}",
        String::from_utf8_lossy(&bundle_run.stderr)
    );
    assert_eq!(inline_run.stdout, bundle_run.stdout);
    assert!(!command()
        .arg("pack")
        .arg(&input)
        .arg(&bundle)
        .output()
        .unwrap()
        .status
        .success());
    assert!(command()
        .arg("unpack")
        .arg(&bundle)
        .arg(&output)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!command()
        .arg("unpack")
        .arg(&bundle)
        .arg(&output)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&input).unwrap(), original);
    assert_eq!(
        scene_io::decode(&std::fs::read_to_string(output).unwrap()).unwrap(),
        scene
    );
    scene.assets[0].name = "Updated ground".into();
    std::fs::write(&input, scene_io::encode(&scene).unwrap()).unwrap();
    assert!(command()
        .arg("update")
        .arg(&input)
        .arg(&bundle)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(scene_io::load_bundle(&bundle).unwrap(), scene);
    assert!(!command()
        .arg("update")
        .arg(&input)
        .arg(root.join("missing"))
        .output()
        .unwrap()
        .status
        .success());
    std::fs::remove_dir_all(root).unwrap();
}
