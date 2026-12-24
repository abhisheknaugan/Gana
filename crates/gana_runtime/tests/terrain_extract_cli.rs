use gana_core::{scene_io, HeightField, MeshAsset, Scene, TerrainAsset};
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn terrain_extraction_preserves_source_and_never_overwrites() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "gana-terrain-extract-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("scene.gana-scene");
    let output = dir.join("ground.gana-terrain");
    let field = HeightField::flat(17, 17, 1., 4.).unwrap();
    let mut scene = Scene::default();
    let mesh = scene
        .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
        .unwrap();
    let terrain = TerrainAsset { mesh, field };
    scene.terrains.push(terrain.clone());
    let original = scene_io::encode(&scene).unwrap();
    std::fs::write(&input, &original).unwrap();
    let run = |id: u64| {
        Command::new(env!("CARGO_BIN_EXE_gana_terrain_extract"))
            .arg(&input)
            .arg(id.to_string())
            .arg(&output)
            .output()
            .unwrap()
    };
    assert!(!run(0).status.success());
    assert!(!output.exists());
    assert!(run(mesh).status.success());
    assert_eq!(TerrainAsset::load_document(&output).unwrap(), terrain);
    let saved = std::fs::read(&output).unwrap();
    assert!(!run(mesh).status.success());
    assert_eq!(std::fs::read(&output).unwrap(), saved);
    assert_eq!(std::fs::read_to_string(&input).unwrap(), original);
    let bundle = dir.join("bundle");
    scene_io::save_bundle(&bundle, &scene).unwrap();
    let extracted = dir.join("bundle-ground.gana-terrain");
    let result = Command::new(env!("CARGO_BIN_EXE_gana_terrain_extract"))
        .arg(&bundle)
        .arg(mesh.to_string())
        .arg(&extracted)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(TerrainAsset::load_document(&extracted).unwrap(), terrain);
    std::fs::remove_dir_all(dir).unwrap();
}
