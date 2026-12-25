use gana_core::{prefab::Prefab, scene_io, Scene, SceneObject, Transform};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn prefab_inspector_reports_updates_without_writing_inputs() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gana-prefab-inspect-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let mut source = Scene::default();
    source.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Original".into(),
        transform: Transform::default(),
    });
    let prefab = Prefab::from_scene(&source, 1).unwrap();
    let mut scene = Scene::default();
    let root = prefab
        .instantiate_linked(&mut scene, Transform::default(), "tree.prefab".into())
        .unwrap();
    scene.objects[0].name = "Local".into();
    source.objects[0].name = "Updated".into();
    let updated = Prefab::from_scene(&source, 1).unwrap().encode().unwrap();
    let encoded = scene_io::encode(&scene).unwrap();
    let scene_path = dir.join("scene.gana-scene");
    let prefab_path = dir.join("tree.prefab");
    let bundle = dir.join("bundle");
    std::fs::write(&scene_path, &encoded).unwrap();
    std::fs::write(&prefab_path, &updated).unwrap();
    scene_io::save_bundle(&bundle, &scene).unwrap();
    for input in [&scene_path, &bundle] {
        for revert in [false, true] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_gana_prefab_inspect"));
            command
                .arg(input)
                .arg(&prefab_path)
                .arg(root.to_string())
                .arg("--json");
            if revert {
                command.arg("--revert");
            }
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report = json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
            assert_eq!(report["version"], 1);
            assert_eq!(report["properties"][0]["property"].as_str(), Some("Name"));
            assert_eq!(
                report["properties"][0]["preserved"].as_bool(),
                Some(!revert)
            );
        }
    }
    let failed = Command::new(env!("CARGO_BIN_EXE_gana_prefab_inspect"))
        .arg(&scene_path)
        .arg(&prefab_path)
        .arg("999")
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert_eq!(std::fs::read_to_string(scene_path).unwrap(), encoded);
    assert_eq!(std::fs::read_to_string(prefab_path).unwrap(), updated);
    assert_eq!(scene_io::load_bundle(&bundle).unwrap(), scene);
    std::fs::remove_dir_all(dir).unwrap();
}
