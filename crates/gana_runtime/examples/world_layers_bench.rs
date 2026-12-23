//! Compare atomic layer batches with repeated single-layer validation.
use gana_core::{CellCoord, Scene, SceneObject, Transform};
use gana_runtime::{
    WorldBundle, WorldChangeLayer, WorldChangeLayers, WorldChangePatch, WorldChanges,
    WorldLayerEdit,
};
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
    let count: usize = args
        .next()
        .map_or(Ok(8), |v| v.parse().map_err(|_| "Invalid layer count"))?;
    let iterations: usize = args
        .next()
        .map_or(Ok(3), |v| v.parse().map_err(|_| "Invalid iteration count"))?;
    if !(1..=32).contains(&count) || !(1..=10).contains(&iterations) || args.next().is_some() {
        return Err("Use layers 1..32 and iterations 1..10".into());
    }
    let mut scene = Scene::default();
    for i in 0..count {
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
    let path =
        std::env::temp_dir().join(format!("gana-layer-bench-{}-{nonce}", std::process::id()));
    let bundle = WorldBundle::export_new(&path, &scene, 10.)?;
    let _cleanup = TemporaryBundle(path);
    let empty = WorldChanges::default();
    let mut stack = WorldChangeLayers::new(empty.clone(), &bundle)?;
    let mut insertions = Vec::new();
    for i in 0..count {
        let cell = CellCoord { x: i as i32, z: 0 };
        let base = bundle.store.load(cell)?;
        let mut changed = empty.clone();
        changed.set_transform(
            &bundle.catalog,
            cell,
            &base,
            i as u64 + 1,
            Transform {
                position: [i as f32 * 10. + 1., 1., 1.],
                ..Default::default()
            },
        )?;
        insertions.push(WorldLayerEdit::Insert {
            index: i,
            layer: WorldChangeLayer::new(
                i as u64 + 1,
                format!("Layer {i}"),
                WorldChangePatch::between(&empty, &changed),
            )?,
        });
    }
    stack.apply_edits(&insertions, &bundle)?;
    let expected = stack.resolved().encode()?;
    let off: Vec<_> = (0..count)
        .map(|i| WorldLayerEdit::SetEnabled {
            id: i as u64 + 1,
            enabled: false,
        })
        .collect();
    let on: Vec<_> = (0..count)
        .map(|i| WorldLayerEdit::SetEnabled {
            id: i as u64 + 1,
            enabled: true,
        })
        .collect();
    let mut batch = stack.clone();
    let start = Instant::now();
    for _ in 0..iterations {
        batch.apply_edits(&off, &bundle)?;
        batch.apply_edits(&on, &bundle)?;
    }
    let batch_ms = start.elapsed().as_secs_f64() * 1000.;
    let mut single = stack;
    let start = Instant::now();
    for _ in 0..iterations {
        for id in 1..=count {
            single.set_enabled(id as u64, false, &bundle)?;
        }
        for id in 1..=count {
            single.set_enabled(id as u64, true, &bundle)?;
        }
    }
    let single_ms = start.elapsed().as_secs_f64() * 1000.;
    if batch.resolved().encode()? != expected || single.resolved().encode()? != expected {
        return Err("Layer benchmark did not restore the original stack".into());
    }
    black_box(batch);
    println!("{{\"layers\":{count},\"iterations\":{iterations},\"batch_ms\":{batch_ms:.3},\"individual_ms\":{single_ms:.3}}}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
