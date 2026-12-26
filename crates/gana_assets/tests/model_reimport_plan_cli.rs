use gana_assets::{import_model_snapshot, AssetRegistry};
use gana_core::{scene_io, Scene};

#[test]
fn plan_and_verify_do_not_write_project_files() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-plan-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let model = root.join("model.obj");
    std::fs::write(&model, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let mut registry = AssetRegistry::default();
    registry.index_model(&root, "model.obj").unwrap();
    let mut scene = Scene::default();
    let (asset, _) = import_model_snapshot(&model).unwrap();
    let mesh = scene.add_asset(asset).unwrap();
    scene.register_source(mesh, "model.obj".into()).unwrap();
    let registry_path = root.join("registry.txt");
    let scene_path = root.join("scene.gana");
    std::fs::write(&registry_path, registry.encode().unwrap()).unwrap();
    std::fs::write(&scene_path, scene_io::encode(&scene).unwrap()).unwrap();
    std::fs::write(&model, "v 0 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let before: Vec<_> = [&model, &registry_path, &scene_path]
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    for verify in [false, true] {
        let mut command =
            std::process::Command::new(env!("CARGO_BIN_EXE_gana_model_reimport_plan"));
        command.arg(&root).arg(&registry_path).arg(&scene_path);
        if verify {
            command.arg("--verify");
        }
        let output = command.arg("model.obj").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
        assert_eq!(report["verified"].as_bool(), Some(verify));
        assert_eq!(report["models"].len(), 1);
        if verify {
            assert_ne!(
                report["models"][0]["old_mesh"],
                report["models"][0]["new_mesh"]
            );
        }
    }
    for (path, bytes) in [&model, &registry_path, &scene_path].iter().zip(before) {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
    std::fs::remove_dir_all(root).unwrap();
}
