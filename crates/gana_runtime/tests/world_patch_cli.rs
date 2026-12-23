use gana_core::{CellCoord, Scene, SceneObject, Transform};
use gana_runtime::{WorldBundle, WorldChangePatch, WorldChanges};
use std::{
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn cli(args: &[&Path]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gana_world_patch"))
        .args(args)
        .output()
        .unwrap()
}

fn layers_cli(args: &[&Path]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gana_world_layers"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn patch_cli_inspects_composes_and_applies_without_writing_on_conflict() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("gana-patch-cli-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let scene = Scene {
        objects: vec![SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Object".into(),
            transform: Transform {
                position: [1., 0., 1.],
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bundle_path = root.join("bundle");
    let bundle = WorldBundle::export_new(&bundle_path, &scene, 10.).unwrap();
    let cell = CellCoord { x: 0, z: 0 };
    let base = bundle.store.load(cell).unwrap();
    let empty = WorldChanges::default();
    let mut changed = empty.clone();
    changed
        .set_transform(
            &bundle.catalog,
            cell,
            &base,
            1,
            Transform {
                position: [1., 2., 1.],
                ..Default::default()
            },
        )
        .unwrap();
    let patch = WorldChangePatch::between(&empty, &changed);
    let patch_path = root.join("patch");
    let inverse_path = root.join("inverse");
    let composed_path = root.join("composed");
    let empty_path = root.join("empty");
    let output_path = root.join("output");
    patch.save(&patch_path).unwrap();
    empty.save(&empty_path).unwrap();
    let verb = |s: &str| std::path::PathBuf::from(s);
    let changed_path = root.join("changed");
    let diff_path = root.join("diff");
    changed.save(&changed_path).unwrap();
    assert!(
        cli(&[&verb("diff"), &empty_path, &changed_path, &diff_path])
            .status
            .success()
    );
    assert_eq!(
        WorldChangePatch::load(&diff_path)
            .unwrap()
            .encode()
            .unwrap(),
        patch.encode().unwrap()
    );
    let inspect = cli(&[&verb("inspect"), &patch_path]);
    assert!(inspect.status.success());
    assert!(String::from_utf8(inspect.stdout)
        .unwrap()
        .contains("Objects: 1"));
    assert!(cli(&[&verb("inverse"), &patch_path, &inverse_path])
        .status
        .success());
    assert!(
        cli(&[&verb("compose"), &patch_path, &inverse_path, &composed_path])
            .status
            .success()
    );
    assert!(WorldChangePatch::load(&composed_path).unwrap().is_empty());
    assert!(cli(&[
        &verb("apply"),
        &bundle_path,
        &empty_path,
        &patch_path,
        &output_path
    ])
    .status
    .success());
    assert_eq!(
        WorldChanges::load(&output_path).unwrap().encode().unwrap(),
        changed.encode().unwrap()
    );
    let mut layers = gana_runtime::WorldChangeLayers::new(empty.clone(), &bundle).unwrap();
    layers
        .push(
            gana_runtime::WorldChangeLayer::new(1, "Placement".into(), patch.clone()).unwrap(),
            &bundle,
        )
        .unwrap();
    let layer_path = root.join("layers");
    let disabled_path = root.join("disabled");
    let resolved_path = root.join("resolved");
    layers.save(&layer_path).unwrap();
    assert!(layers_cli(&[&verb("inspect"), &bundle_path, &layer_path])
        .status
        .success());
    assert!(
        layers_cli(&[&verb("resolve"), &bundle_path, &layer_path, &resolved_path])
            .status
            .success()
    );
    assert_eq!(
        WorldChanges::load(&resolved_path)
            .unwrap()
            .encode()
            .unwrap(),
        changed.encode().unwrap()
    );
    assert!(layers_cli(&[
        &verb("disable"),
        &bundle_path,
        &layer_path,
        &verb("1"),
        &disabled_path
    ])
    .status
    .success());
    assert!(
        !gana_runtime::WorldChangeLayers::load(&disabled_path, &bundle)
            .unwrap()
            .layers()[0]
            .enabled()
    );
    let batch_path = root.join("batch");
    assert!(layers_cli(&[
        &verb("disable-many"),
        &bundle_path,
        &layer_path,
        &verb("1"),
        &batch_path
    ])
    .status
    .success());
    assert!(!gana_runtime::WorldChangeLayers::load(&batch_path, &bundle)
        .unwrap()
        .layers()[0]
        .enabled());
    let saved_batch = std::fs::read(&batch_path).unwrap();
    assert!(!layers_cli(&[
        &verb("enable-many"),
        &bundle_path,
        &batch_path,
        &verb("1,999"),
        &batch_path
    ])
    .status
    .success());
    assert_eq!(std::fs::read(&batch_path).unwrap(), saved_batch);
    let baked_path = root.join("baked");
    assert!(layers_cli(&[
        &verb("bake"),
        &bundle_path,
        &layer_path,
        &verb("1"),
        &baked_path
    ])
    .status
    .success());
    let baked = gana_runtime::WorldChangeLayers::load(&baked_path, &bundle).unwrap();
    assert!(baked.layers().is_empty());
    assert_eq!(
        baked.resolved().encode().unwrap(),
        changed.encode().unwrap()
    );
    let previous = std::fs::read(&output_path).unwrap();
    assert!(!cli(&[
        &verb("apply"),
        &bundle_path,
        &output_path,
        &patch_path,
        &output_path
    ])
    .status
    .success());
    assert_eq!(std::fs::read(&output_path).unwrap(), previous);
    std::fs::remove_dir_all(root).unwrap();
}
