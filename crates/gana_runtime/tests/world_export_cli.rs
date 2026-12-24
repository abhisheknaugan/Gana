use gana_core::{scene_io, CellCoord, HeightField, Scene, SceneObject, TerrainAsset, Transform};
use gana_runtime::WorldBundle;
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn world_export_accepts_scene_bundles_and_terrain_cell_storage() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-world-export-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let field = HeightField::flat(9, 9, 1., 0.).unwrap();
    let mesh = field.to_mesh().unwrap().content_id();
    let mut scene = Scene::default();
    scene
        .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(mesh),
        material: None,
        name: "Ground".into(),
        transform: Transform {
            position: [1., 0., 1.],
            ..Default::default()
        },
    });
    let input = root.join("scene-bundle");
    scene_io::save_bundle(&input, &scene).unwrap();
    let output = root.join("world");
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_world_export"));
    let result = run()
        .arg(&input)
        .arg(&output)
        .args(["10", "--terrain-bundles"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let world = WorldBundle::open(&output).unwrap();
    let cell = CellCoord { x: 0, z: 0 };
    assert_eq!(world.store.load(cell).unwrap().objects, scene.objects);
    assert!(output.join("cell_0_0.bundle").is_dir());
    assert!(!run()
        .arg(&input)
        .arg(&output)
        .args(["10", "--terrain-bundles"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!run()
        .arg(&input)
        .arg(root.join("invalid"))
        .arg("NaN")
        .output()
        .unwrap()
        .status
        .success());
    assert!(!root.join("invalid").exists());
    std::fs::remove_dir_all(root).unwrap();
}
