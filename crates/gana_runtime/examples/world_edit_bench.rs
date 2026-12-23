//! Synthetic synchronous live edit and undo cost across a streamed world.
use gana_core::{CellCoord, Scene, SceneObject, Transform};
use gana_runtime::{StreamConfig, StreamedWorld, WorldBundle, WorldChangeHistory, WorldChanges};
use std::{
    hint::black_box,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct TemporaryBundle(PathBuf);

impl Drop for TemporaryBundle {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let cells: usize = args
        .next()
        .map_or(Ok(64), |s| s.parse().map_err(|_| "Invalid cell count"))?;
    let iterations: usize = args
        .next()
        .map_or(Ok(20), |s| s.parse().map_err(|_| "Invalid iterations"))?;
    if !(1..=256).contains(&cells) || !(1..=1000).contains(&iterations) || args.next().is_some() {
        return Err("Use cells 1..256 and iterations 1..1000".into());
    }
    let mut scene = Scene::default();
    for i in 0..cells {
        scene.objects.push(SceneObject {
            id: i as u64 + 1,
            parent: None,
            mesh: None,
            material: None,
            name: format!("Object {i}"),
            transform: Transform {
                position: [i as f32 * 10. + 1., 0., 1.],
                ..Default::default()
            },
        });
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("gana-edit-bench-{}-{nonce}", std::process::id()));
    let bundle = WorldBundle::export_new(&path, &scene, 10.)?;
    let _cleanup = TemporaryBundle(path);
    let mut initial = WorldChanges::default();
    for i in 0..cells {
        let cell = CellCoord { x: i as i32, z: 0 };
        let base = bundle.store.load(cell)?;
        initial.set_transform(
            &bundle.catalog,
            cell,
            &base,
            i as u64 + 1,
            Transform {
                position: [i as f32 * 10. + 1., 1., 1.],
                ..Default::default()
            },
        )?;
    }
    let expected = initial.encode()?;
    let mut world = StreamedWorld::with_changes(
        bundle,
        StreamConfig {
            load_distance: 0.,
            unload_distance: 0.,
            max_resident: 1,
            max_in_flight: 1,
        },
        initial,
    )?;
    let mut history = WorldChangeHistory::new(8)?;
    let start = Instant::now();
    for _ in 0..iterations {
        world.edit_world_transforms(
            &mut history,
            &[(
                CellCoord { x: 0, z: 0 },
                1,
                Transform {
                    position: [1., 2., 1.],
                    ..Default::default()
                },
            )],
        )?;
        if !world.undo_world_edit(&mut history)? {
            return Err("Expected an undoable edit".into());
        }
        black_box(world.persistent_changes());
    }
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    if world
        .persistent_changes()
        .ok_or("Missing change set")?
        .encode()?
        != expected
    {
        return Err("Undo did not restore the initial change set".into());
    }
    world.shutdown()?;
    println!("{{\"cells\":{cells},\"iterations\":{iterations},\"elapsed_ms\":{elapsed:.3},\"ms_per_edit_undo\":{:.3}}}", elapsed / iterations as f64);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
