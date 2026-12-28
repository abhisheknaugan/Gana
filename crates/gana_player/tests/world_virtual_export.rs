use gana_core::{
    scene_io, CellCoord, Material, MaterialTextureChannel, Mesh, MeshAsset, Scene, SceneObject,
    Texture, TextureUsage, Transform, VirtualTextureBinding, VirtualTextureSource,
};
use gana_runtime::WorldBundle;
use std::{
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn portable_world_export_copies_products_before_publishing() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-world-virtual-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let image = Texture::new(2, 2, [20, 40, 80, 255].repeat(4)).unwrap();
    let source = root.join("source.png");
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    gana_assets::build_virtual_texture(&source, &project.join("product"), 32, TextureUsage::Color)
        .unwrap();
    let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap();
    let mut scene = Scene::default();
    let mesh = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    for (id, x) in [(1, 1.), (2, 21.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Triangle".into(),
            transform: Transform {
                position: [x, 0., 1.],
                ..Default::default()
            },
        });
    }
    scene
        .set_virtual_texture_binding(VirtualTextureBinding {
            mesh,
            material: 0,
            channel: MaterialTextureChannel::BaseColor,
            manifest: "product/pages.gvt".into(),
        })
        .unwrap();
    let input = root.join("scene");
    scene_io::save_bundle(&input, &scene).unwrap();
    let output = root.join("world");
    let run = || Command::new(env!("CARGO_BIN_EXE_gana_world_export_portable"));
    let failed = run().arg(&input).arg(&output).arg("10").output().unwrap();
    assert!(!failed.status.success());
    assert!(!output.exists());
    let result = run()
        .arg(&input)
        .arg(&output)
        .args(["10", "--asset-root"])
        .arg(&project)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let relocated = root.join("relocated");
    std::fs::rename(&output, &relocated).unwrap();
    let world = WorldBundle::open(&relocated).unwrap();
    let cell = world.store.load(CellCoord { x: 2, z: 0 }).unwrap();
    let resolved = gana_assets::resolve_virtual_texture_bindings(&cell, &relocated).unwrap();
    assert_eq!(
        resolved[0].source.read_page(0, 0, 0).unwrap().pixels()[..4],
        [20, 40, 80, 255]
    );
    let duplicate = run()
        .arg(&input)
        .arg(&relocated)
        .args(["10", "--asset-root"])
        .arg(&project)
        .output()
        .unwrap();
    assert!(!duplicate.status.success());
    assert!(relocated.join("world.gana-catalog").is_file());
    std::fs::remove_dir_all(root).unwrap();
}
