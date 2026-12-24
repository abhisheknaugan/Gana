//! Synthetic CPU benchmark for render-plan asset lookup.
use gana_core::{Affine, Mesh, MeshAsset, Scene};
use gana_runtime::{plan_render_passes, RenderBatch, RenderInstance};
use std::{collections::HashMap, hint::black_box, time::Instant};

fn run() -> Result<(), String> {
    let mut scene = Scene::default();
    let mut ids = Vec::new();
    for i in 0..512 {
        let x = i as f32 * 2.;
        let mesh = Mesh::new(
            vec![[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]],
            vec![[0, 1, 2]],
        )?;
        ids.push(scene.add_asset(MeshAsset::new("Triangle".into(), mesh)?)?);
    }
    let iterations = 20;
    let start = Instant::now();
    for _ in 0..iterations {
        for &id in &ids {
            black_box(scene.asset(black_box(id)).ok_or("Missing mesh")?);
        }
    }
    let linear_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for _ in 0..iterations {
        let index: HashMap<_, _> = scene.assets.iter().map(|asset| (asset.id, asset)).collect();
        for &id in &ids {
            black_box(index.get(&black_box(id)).ok_or("Missing mesh")?);
        }
    }
    let indexed_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for _ in 0..iterations {
        let batches = ids
            .iter()
            .map(|&mesh| RenderBatch {
                mesh,
                material: None,
                mirrored: false,
                instances: vec![RenderInstance {
                    object: mesh,
                    world: Affine::default(),
                }],
            })
            .collect();
        black_box(plan_render_passes(&scene, batches, [0.; 3], [0., 0., 1.])?);
    }
    let plan_ms = start.elapsed().as_secs_f64() * 1000.;
    println!(
        "assets={} iterations={iterations} linear_lookup_ms={linear_ms:.3} indexed_lookup_including_build_ms={indexed_ms:.3} plan_including_batch_creation_ms={plan_ms:.3}",
        ids.len()
    );
    Ok(())
}

fn main() -> Result<(), String> {
    run()
}
