//! Standalone world loading, eviction and command-line validation.
use gana_core::{Mesh, MeshAsset, Scene, SceneObject, Transform};
use gana_player::world::{check_route, WorldPreview};
use gana_runtime::WorldBundle;
use std::{
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Scratch(PathBuf);
impl Scratch {
    fn world() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-player-world-{}-{nonce}", std::process::id()));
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
        WorldBundle::export_new(&root, &scene, 100.).unwrap();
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
