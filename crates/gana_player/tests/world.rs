//! Standalone world loading, eviction and command-line validation.
use gana_core::{BoxCollider, Mesh, MeshAsset, PlayerStart, Scene, SceneObject, Transform};
use gana_player::world::{check_route, StreamedGame, WorldPreview};
use gana_runtime::WorldBundle;
use std::{
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);
impl Scratch {
    fn world() -> Self {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let asset = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene.objects = [1., 601.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| SceneObject {
                id: i as u64 + 1,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: format!("Object {i}"),
                transform: Transform {
                    position: [x, 5., 6.],
                    ..Default::default()
                },
            })
            .collect();
        Self::scene(&scene, 100.)
    }

    fn scene(scene: &Scene, cell_size: f64) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-player-world-{}-{nonce}", std::process::id()));
        WorldBundle::export_new(&root, scene, cell_size).unwrap();
        Self(root)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn await_object(preview: &mut WorldPreview, position: [f64; 2], id: u64, absent: u64) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        preview.update(position).unwrap();
        let objects = &preview.scene().objects;
        if objects.iter().any(|o| o.id == id) && !objects.iter().any(|o| o.id == absent) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stream did not settle: {:?}",
            preview.diagnostics()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn preview_streams_and_evicts_without_modifying_bundle() {
    let scratch = Scratch::world();
    let mut preview = WorldPreview::open(&scratch.0).unwrap();
    await_object(&mut preview, [1., 1.], 1, 2);
    await_object(&mut preview, [601., 1.], 2, 1);
    await_object(&mut preview, [1., 1.], 1, 2);
    drop(preview);
    check_route(&scratch.0, &[[1., 1.], [601., 1.], [1., 1.]]).unwrap();
    assert!(WorldBundle::open(&scratch.0).is_ok());
}

#[test]
fn corrupted_cell_is_reported_by_preview_and_route_check() {
    let scratch = Scratch::world();
    std::fs::write(scratch.0.join("cell_0_0.gana"), b"invalid scene").unwrap();
    let mut preview = WorldPreview::open(&scratch.0).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Err(error) = preview.update([1., 1.]) {
            assert!(error.contains("World cell (0, 0)"), "{error}");
            break;
        }
        assert!(Instant::now() < deadline, "corrupt cell was not reported");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(check_route(&scratch.0, &[[1., 1.]]).is_err());
}

#[test]
fn world_cli_checks_routes_and_rejects_invalid_arguments() {
    let scratch = Scratch::world();
    let player = env!("CARGO_BIN_EXE_gana_player");
    let output = Command::new(player)
        .arg("--world")
        .arg(&scratch.0)
        .args([
            "--world-check",
            "--observer",
            "1",
            "1",
            "--observer",
            "601",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("World stop (601, 1)"));
    for args in [
        vec!["--observer", "NaN", "0"],
        vec!["--world-check", "--world-smoke"],
        vec!["--headless-ticks", "1"],
        vec!["--observer", "1"],
    ] {
        let output = Command::new(player)
            .arg("--world")
            .arg(&scratch.0)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!output.stderr.is_empty());
    }
    assert!(check_route(&scratch.0.join("missing"), &[[0., 0.]]).is_err());
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn world_preview_gpu_smoke() {
    let scratch = Scratch::world();
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--observer", "1", "1", "--world-smoke"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("World preview smoke passed"));
}

#[test]
fn streamed_gameplay_preserves_motion_and_collides_after_cell_changes() {
    let mut scene = Scene {
        player_start: Some(PlayerStart {
            position: [0., 0.01, 0.],
            yaw: 0.,
            pitch: 0.,
        }),
        ..Default::default()
    };
    for (id, position) in [
        (1, [0., -0.5, 0.]),
        (2, [0., 1., 300.]),
        (3, [0., 0., -100.]),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position,
                ..Default::default()
            },
        });
    }
    for (object, half_extents) in [(1, [20., 0.5, 400.]), (2, [2., 1., 3.])] {
        scene.box_colliders.push(BoxCollider {
            object,
            half_extents,
            trigger: false,
            body: None,
        });
    }
    let scratch = Scratch::scene(&scene, 100.);
    let (mut game, _, mut session) = StreamedGame::start(&scratch.0).unwrap();
    assert!(session.scene().objects.iter().any(|o| o.id == 3));
    session.input().set_key(87, true);
    game.advance_ticks(&mut session, 3900).unwrap();
    let position = session.character().position;
    assert!(position[2] > 296. && position[2] < 297., "{position:?}");
    assert!(session.character().grounded);
    assert!(session.scene().objects.iter().any(|o| o.id == 2));
    assert!(!session.scene().objects.iter().any(|o| o.id == 3));
    assert!(session.water_seconds() > 64.);
}

#[test]
fn streamed_gameplay_rejects_legacy_catalog_and_unsupported_systems() {
    let scratch = Scratch::world();
    let catalog = scratch.0.join("world.gana-catalog");
    let text = std::fs::read_to_string(&catalog)
        .unwrap()
        .replace("gana-world-catalog 2", "gana-world-catalog 1");
    std::fs::write(catalog, text).unwrap();
    assert!(StreamedGame::start(&scratch.0)
        .err()
        .unwrap()
        .contains("Re-export"));
    let scene = Scene {
        visual_graph: Some("unsupported".into()),
        ..Default::default()
    };
    assert!(gana_runtime::PlaySession::validate_streamed_static_scene(&scene).is_err());
}

#[test]
fn streamed_scene_replacement_is_transactional() {
    let scene = Scene::default();
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 2., 0.], &[]).unwrap();
    session.advance(0.1).unwrap();
    let position = session.character().position;
    let invalid = Scene {
        box_colliders: vec![BoxCollider {
            object: 999,
            half_extents: [1.; 3],
            trigger: false,
            body: None,
        }],
        ..Default::default()
    };
    assert!(session.replace_streamed_static_scene(&invalid).is_err());
    assert_eq!(session.character().position, position);
    assert!(session.scene().box_colliders.is_empty());
    session.replace_streamed_static_scene(&scene).unwrap();
    assert_eq!(session.character().position, position);
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an interactive Windows OpenGL session"]
fn streamed_gameplay_gpu_smoke() {
    let mut scene = Scene::default();
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )
    .unwrap();
    let asset = scene
        .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
        .unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(asset),
        material: None,
        name: "Triangle".into(),
        transform: Transform {
            position: [0., 3.6, 5.],
            ..Default::default()
        },
    });
    let scratch = Scratch::scene(&scene, 100.);
    let output = Command::new(env!("CARGO_BIN_EXE_gana_player"))
        .arg("--world")
        .arg(&scratch.0)
        .args(["--world-play", "--smoke-test"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Streamed gameplay viewport smoke passed")
    );
}

#[test]
fn streamed_static_replacement_preserves_trigger_transitions() {
    let mut scene = Scene::default();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: None,
        material: None,
        name: "Trigger".into(),
        transform: Transform {
            position: [0., 1., 0.],
            ..Default::default()
        },
    });
    scene.box_colliders.push(BoxCollider {
        object: 1,
        half_extents: [2., 2., 2.],
        trigger: true,
        body: None,
    });
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 0., 0.], &scene.box_colliders)
            .unwrap();
    let initial = session.drain_trigger_events();
    assert!(initial.iter().any(|e| e.trigger == 1 && e.entered));
    session.replace_streamed_static_scene(&scene).unwrap();
    assert!(session.drain_trigger_events().is_empty());
    session
        .replace_streamed_static_scene(&Scene::default())
        .unwrap();
    let removed = session.drain_trigger_events();
    assert!(removed.iter().any(|e| e.trigger == 1 && !e.entered));
}

#[test]
#[ignore = "Run explicitly to measure static snapshot rebuild cost"]
fn streamed_static_snapshot_rebuild_benchmark() {
    let mut scene = Scene::default();
    for i in 0..256_u64 {
        scene.objects.push(SceneObject {
            id: i + 1,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Box {i}"),
            transform: Transform {
                position: [(i % 16) as f32 * 3., 0., (i / 16) as f32 * 3.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: i + 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        });
    }
    let mut session =
        gana_runtime::PlaySession::new_with_colliders(&scene, [0., 2., 0.], &scene.box_colliders)
            .unwrap();
    let start = Instant::now();
    for _ in 0..10 {
        session
            .replace_streamed_static_scene(std::hint::black_box(&scene))
            .unwrap();
    }
    println!(
        "Static snapshot rebuild: 256 boxes, 10 iterations, {:.3} ms total, debug_assertions={}",
        start.elapsed().as_secs_f64() * 1000.,
        cfg!(debug_assertions)
    );
}
