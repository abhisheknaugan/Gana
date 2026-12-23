//! Synthetic cost of validating and applying persistent cell transforms.
use gana_core::{CellCoord, Scene, SceneObject, Transform, WorldSceneCells};
use gana_runtime::WorldChanges;
use std::{fmt::Write, hint::black_box, time::Instant};

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let side: usize = args
        .next()
        .map_or(Ok(32), |s| s.parse().map_err(|_| "Invalid side"))?;
    let iterations: usize = args
        .next()
        .map_or(Ok(20), |s| s.parse().map_err(|_| "Invalid iterations"))?;
    if !(2..=64).contains(&side) || !(1..=1000).contains(&iterations) || args.next().is_some() {
        return Err("Use side 2..64 and iterations 1..1000".into());
    }
    let mut scene = Scene::default();
    let mut changes = String::from("gana-world-changes 2\n");
    for z in 0..side {
        for x in 0..side {
            let id = (z * side + x + 1) as u64;
            let px = 1. + x as f32 * 0.9;
            let pz = 1. + z as f32 * 0.9;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform {
                    position: [px, 0., pz],
                    ..Default::default()
                },
            });
            writeln!(
                &mut changes,
                "transform 0 0 {id} {px} 1 {pz} 0 0 0 1 1 1 from {px} 0 {pz} 0 0 0 1 1 1"
            )
            .map_err(|e| e.to_string())?;
        }
    }
    let split = WorldSceneCells::split(&scene, 64.)?;
    let catalog = split.catalog()?;
    let cell = CellCoord { x: 0, z: 0 };
    let base = &split.cells[&cell];
    let changes = WorldChanges::decode(&changes)?;
    let start = Instant::now();
    for _ in 0..iterations {
        let mut copy = base.clone();
        changes.apply_to_cell(&catalog, cell, &mut copy)?;
        black_box(copy);
    }
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    println!(
        "{{\"objects\":{},\"iterations\":{},\"elapsed_ms\":{:.3},\"ms_per_apply\":{:.3}}}",
        side * side,
        iterations,
        elapsed,
        elapsed / iterations as f64
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
