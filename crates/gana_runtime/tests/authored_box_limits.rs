use gana_core::{BoxBody, BoxCollider, BoxDistanceLimit, Scene, SceneObject, Transform};
use gana_runtime::{PlaySession, SceneRigidBoxes};

#[test]
fn world_export_preserves_local_limits_and_rejects_cross_cell_limits() {
    let mut scene = Scene::default();
    for (id, x) in [(1, 1.), (2, 4.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Box {id}"),
            transform: Transform {
                position: [x, 0., 1.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: id,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
    }
    scene.box_distance_limits.push(BoxDistanceLimit {
        a: 1,
        b: 2,
        min_distance: 2.,
        max_distance: 5.,
    });
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-limit-world-{}-{nonce}", std::process::id()));
    let bundle =
        gana_runtime::WorldBundle::export_new_with_terrain_bundles(&root, &scene, 10.).unwrap();
    let cell = bundle
        .store
        .load(gana_core::CellCoord { x: 0, z: 0 })
        .unwrap();
    assert_eq!(cell.box_distance_limits, scene.box_distance_limits);
    drop(bundle);
    std::fs::remove_dir_all(&root).unwrap();
    scene.objects[1].transform.position[0] = 12.;
    assert!(gana_runtime::WorldBundle::export_new(&root, &scene, 10.).is_err());
    assert!(!root.exists());
}

#[test]
fn authored_limits_load_into_play_sessions() {
    let mut scene = Scene::default();
    for (id, x) in [(1, 0.), (2, 8.)] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Box {id}"),
            transform: Transform {
                position: [x, 0., 0.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: id,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
    }
    scene.box_distance_limits.push(BoxDistanceLimit {
        a: 1,
        b: 2,
        min_distance: 2.,
        max_distance: 5.,
    });
    let scene = gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene).unwrap()).unwrap();
    let original = gana_runtime::run_headless(&scene, 1).unwrap();
    let mut changed = scene.clone();
    changed.box_distance_limits[0].max_distance = 6.;
    assert_ne!(
        original.fingerprint,
        gana_runtime::run_headless(&changed, 1).unwrap().fingerprint
    );
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("gana-limits-{}-{nonce}.gana", std::process::id()));
    std::fs::write(&path, gana_core::scene_io::encode(&scene).unwrap()).unwrap();
    let run = |limit| {
        std::process::Command::new(env!("CARGO_BIN_EXE_gana_headless"))
            .arg(&path)
            .args([
                "1",
                "--json",
                "--verify-repeat",
                "--max-distance-limit-error",
                limit,
            ])
            .output()
            .unwrap()
    };
    let failed = run("2");
    assert_eq!(failed.status.code(), Some(1));
    let report = json::parse(std::str::from_utf8(&failed.stdout).unwrap()).unwrap();
    assert_eq!(report["peak_distance_limit_error"].as_f32(), Some(3.));
    assert_eq!(
        report["distance_limit_budget_passed"].as_bool(),
        Some(false)
    );
    assert!(run("3").status.success());
    assert!(!run("NaN").status.success());
    let rigid = |limit| {
        std::process::Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
            .arg(&path)
            .args([
                "1",
                "--json",
                "--verify-repeat",
                "--max-distance-limit-error",
                limit,
            ])
            .output()
            .unwrap()
    };
    let failed = rigid("2");
    assert_eq!(failed.status.code(), Some(1));
    let report = json::parse(std::str::from_utf8(&failed.stdout).unwrap()).unwrap();
    assert_eq!(report["worst_distance_limit"]["a"].as_u64(), Some(1));
    assert_eq!(report["worst_distance_limit"]["b"].as_u64(), Some(2));
    assert_eq!(report["worst_distance_limit"]["tick"].as_u64(), Some(0));
    assert_eq!(
        report["worst_distance_limit"]["signed_error"].as_f32(),
        Some(3.)
    );
    assert_eq!(report["peak_distance_limit_error"].as_f32(), Some(3.));
    assert_eq!(
        report["distance_limit_budget_passed"].as_bool(),
        Some(false)
    );
    assert!(rigid("3").status.success());
    assert!(!rigid("NaN").status.success());
    let tuned = std::process::Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["1", "--json", "--distance-limit-passes", "16"])
        .output()
        .unwrap();
    assert!(tuned.status.success());
    let tuned_report = json::parse(std::str::from_utf8(&tuned.stdout).unwrap()).unwrap();
    assert_eq!(
        tuned_report["distance_limit_iterations"].as_usize(),
        Some(16)
    );
    let invalid = std::process::Command::new(env!("CARGO_BIN_EXE_gana_rigid_headless"))
        .arg(&path)
        .args(["1", "--distance-limit-passes", "0"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    std::fs::remove_file(path).unwrap();
    let mut session = PlaySession::new(&scene, [0., 10., 0.]).unwrap();
    assert_eq!(session.distance_limit_diagnostics()[0].error, 3.);
    session.advance(1. / 60.).unwrap();
    assert!(session.distance_limit_diagnostics()[0].error.abs() < 1e-4);
    let mut preview = SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
    assert_eq!(preview.world().distance_limit_diagnostics()[0].error, 3.);
    let stats = preview.step_with_stats(1. / 60.).unwrap();
    assert!(stats.distance_limit_solves > 0);
    assert!(preview.world().distance_limit_diagnostics()[0].error.abs() < 1e-4);
}
