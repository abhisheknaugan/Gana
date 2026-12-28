//! Exercise indexing and watching against the checked-in model and material files.
use gana_assets::{import_model_snapshot, AssetRegistry, AssetWatch};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[test]
#[ignore = "filesystem scale benchmark, run explicitly in release mode"]
fn sample_project_scale_benchmark() {
    const MODELS: usize = 1_000;
    let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-sample-scale-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    for file in ["courtyard.mtl", "paving.png"] {
        std::fs::copy(samples.join(file), root.join(file)).unwrap();
    }
    let source = std::fs::read(samples.join("courtyard.obj")).unwrap();
    for index in 0..MODELS {
        std::fs::write(root.join(format!("model-{index}.obj")), &source).unwrap();
    }
    let started = Instant::now();
    let mut registry = AssetRegistry::default();
    for index in 0..MODELS {
        let model = format!("model-{index}.obj");
        assert!(registry
            .index_model(&root, &model)
            .unwrap()
            .unavailable
            .is_empty());
    }
    let indexed = started.elapsed();
    let started = Instant::now();
    for index in 0..MODELS {
        import_model_snapshot(&root.join(format!("model-{index}.obj"))).unwrap();
    }
    let imported = started.elapsed();
    let material = registry.find("courtyard.mtl").unwrap().unwrap();
    let registry = Arc::new(registry);
    let started = Instant::now();
    let watch =
        AssetWatch::start_shared(&root, Arc::clone(&registry), Duration::from_secs(60)).unwrap();
    let deadline = started + Duration::from_secs(60);
    while !watch.ready() {
        assert!(Instant::now() < deadline, "watch initialization timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    let startup = started.elapsed();
    let path = root.join("courtyard.mtl");
    let original = std::fs::read_to_string(&path).unwrap();
    let started = Instant::now();
    std::fs::write(path, format!("{original}\n# changed for scale benchmark\n")).unwrap();
    let report = loop {
        assert!(watch.request_scan());
        std::thread::sleep(Duration::from_millis(20));
        let report = watch.drain_report(&registry).unwrap();
        if report.changed.contains(&material) {
            break report;
        }
        assert!(
            Instant::now() < deadline,
            "material change was not observed"
        );
    };
    let detected = started.elapsed();
    assert_eq!(report.affected.len(), MODELS + 1);
    eprintln!("{MODELS} replicated sample models: index {indexed:?}, decode {imported:?}, watch startup {startup:?}, change detection and impact {detected:?}");
    drop(watch);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sample_models_reimport_after_material_edits() {
    let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "gana-sample-workflow-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&root).unwrap();
    for file in [
        "courtyard.obj",
        "courtyard.mtl",
        "obj-surface.obj",
        "obj-surface.mtl",
        "paving.png",
        "obj-emission.png",
        "obj-normal.png",
        "obj-roughness.png",
        "obj-metallic.png",
    ] {
        std::fs::copy(samples.join(file), root.join(file)).unwrap();
    }
    let mut registry = AssetRegistry::default();
    for model in ["courtyard.obj", "obj-surface.obj"] {
        assert!(registry
            .index_model(&root, model)
            .unwrap()
            .unavailable
            .is_empty());
        import_model_snapshot(&root.join(model)).unwrap();
    }
    let courtyard = registry.find("courtyard.obj").unwrap().unwrap();
    let other = registry.find("obj-surface.obj").unwrap().unwrap();
    let material = registry.find("courtyard.mtl").unwrap().unwrap();
    let texture = registry.find("paving.png").unwrap().unwrap();
    let affected = registry.affected_by(texture).unwrap();
    assert!(affected.contains(&courtyard) && affected.contains(&other));
    let (_, before) = import_model_snapshot(&root.join("courtyard.obj")).unwrap();
    let registry = Arc::new(registry);
    let watch =
        AssetWatch::start_shared(&root, Arc::clone(&registry), Duration::from_secs(60)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !watch.ready() {
        assert!(Instant::now() < deadline, "watch initialization timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    let material_path = root.join("courtyard.mtl");
    let text = std::fs::read_to_string(&material_path).unwrap();
    std::fs::write(
        &material_path,
        format!("{text}\n# changed in workflow test\n"),
    )
    .unwrap();
    let report = loop {
        assert!(watch.request_scan());
        std::thread::sleep(Duration::from_millis(20));
        let report = watch.drain_report(&registry).unwrap();
        if report.changed.contains(&material) {
            break report;
        }
        assert!(
            Instant::now() < deadline,
            "material change was not observed"
        );
    };
    assert!(report.affected.contains(&courtyard));
    assert!(!report.affected.contains(&other));
    let (_, after) = import_model_snapshot(&root.join("courtyard.obj")).unwrap();
    assert_ne!(before, after);

    let mut staged = Arc::clone(&registry);
    std::fs::copy(&material_path, root.join("replacement.mtl")).unwrap();
    let obj = std::fs::read_to_string(root.join("courtyard.obj")).unwrap();
    std::fs::write(
        root.join("courtyard.obj"),
        obj.replace("courtyard.mtl", "replacement.mtl"),
    )
    .unwrap();
    assert!(
        Arc::make_mut(&mut staged)
            .index_model_with_change(&root, "courtyard.obj")
            .unwrap()
            .1
    );
    let replacement = staged.find("replacement.mtl").unwrap().unwrap();
    assert!(staged
        .affected_by(replacement)
        .unwrap()
        .contains(&courtyard));
    assert!(!staged.affected_by(material).unwrap().contains(&courtyard));
    assert!(registry.affected_by(material).unwrap().contains(&courtyard));
    drop(watch);
    std::fs::remove_dir_all(root).unwrap();
}
