use gana_core::{scene_io, HeightField, MeshAsset, Scene, TerrainAsset};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn scene_inspection_reports_terrain_and_mesh_without_modifying_file() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-inspect-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("terrain.gana-scene");
    let mut field = HeightField::flat(4, 3, 1., 0.).unwrap();
    field.paint([1., 1.], 2., 1., 1).unwrap();
    field
        .set_layer_texture(
            1,
            Some(gana_core::Texture::new(1, 1, vec![1, 2, 3, 255]).unwrap()),
        )
        .unwrap();
    let mut scene = Scene::default();
    let mesh = scene
        .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
        .unwrap();
    scene.terrains.push(TerrainAsset { mesh, field });
    let unused = scene
        .add_asset(
            MeshAsset::new(
                "Unused".into(),
                gana_core::Mesh::new(
                    vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                    vec![[0, 1, 2]],
                )
                .unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
    scene.register_source(unused, "unused.obj".into()).unwrap();
    let original = scene_io::encode(&scene).unwrap();
    std::fs::write(&path, &original).unwrap();
    let bundle = root.join("scene.bundle");
    scene_io::save_bundle(&bundle, &scene).unwrap();
    for input in [&path, &bundle] {
        let output = Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
            .arg(input)
            .args(["--json", "--unreferenced-only", "--top", "1"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        assert_eq!(report["version"], 1);
        assert_eq!(report["bundled"].as_bool(), Some(input == &bundle));
        assert_eq!(report["inline_bytes"].as_usize(), Some(original.len()));
        assert_eq!(report["meshes"].len(), 1);
        assert_eq!(
            report["meshes"][0]["id"].as_str(),
            Some(unused.to_string().as_str())
        );
        assert_eq!(
            report["meshes"][0]["scene_unreferenced"].as_bool(),
            Some(true)
        );
        assert_eq!(
            report["terrains"][0]["mesh"].as_str(),
            Some(mesh.to_string().as_str())
        );
    }
    for (budget, passed) in [(original.len(), true), (original.len() - 1, false)] {
        let output = Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
            .arg(&bundle)
            .args(["--json", "--max-inline-bytes", &budget.to_string()])
            .output()
            .unwrap();
        assert_eq!(output.status.success(), passed);
        let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        assert_eq!(report["inline_budget_passed"].as_bool(), Some(passed));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Resave change bytes: +0"));
    assert!(stdout.contains("Legacy inline threshold bytes:"));
    assert!(stdout.contains("Terrain record bytes:"));
    assert!(stdout.contains("Terrain layer and tiling bytes:"));
    assert!(stdout.contains("20 height, 103 paint"));
    assert!(stdout.contains("4x3"));
    assert!(stdout.contains(&format!("Mesh {mesh}")));
    assert!(stdout.contains(&format!(
        "Scene-unreferenced mesh {unused} (source registered: true)"
    )));
    assert!(!stdout.contains(&format!("Scene-unreferenced mesh {mesh}")));
    let filtered = Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
        .arg(&path)
        .args(["--top", "1", "--unreferenced-only"])
        .output()
        .unwrap();
    assert!(filtered.status.success());
    let filtered = String::from_utf8(filtered.stdout).unwrap();
    assert!(filtered.contains(&format!("Mesh {unused}")));
    assert!(!filtered.contains(&format!("Mesh {mesh} ")));
    assert!(!Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
        .arg(&path)
        .args(["--top", "0"])
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    let legacy = original
        .replace("gana-scene 53", "gana-scene 52")
        .replace("rle 0000000c00000000", &"0".repeat(96));
    assert_ne!(legacy, original);
    std::fs::write(&path, &legacy).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Resave change bytes: -76"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);
    std::fs::write(&path, "invalid scene").unwrap();
    assert!(!Command::new(env!("CARGO_BIN_EXE_gana_scene_inspect"))
        .arg(&path)
        .output()
        .unwrap()
        .status
        .success());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir_all(bundle).unwrap();
    std::fs::remove_dir(root).unwrap();
}
