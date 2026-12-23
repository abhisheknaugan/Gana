//! Synthetic CPU cost of vegetation residency and distance filtering.
use gana_core::{
    scatter_vegetation, VegetationLod, VegetationRegion, VegetationSettings, VegetationSpecies,
    VegetationSurface,
};
use gana_runtime::VegetationStream;
use std::{hint::black_box, time::Instant};

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let side: i32 = args
        .next()
        .map_or(Ok(64), |v| v.parse().map_err(|_| "Invalid side"))?;
    let iterations: usize = args
        .next()
        .map_or(Ok(10), |v| v.parse().map_err(|_| "Invalid iterations"))?;
    if !(8..=256).contains(&side) || !(1..=100).contains(&iterations) || args.next().is_some() {
        return Err("Use side 8..256 and iterations 1..100".into());
    }
    let settings = VegetationSettings {
        spacing: 2.,
        density: 1.,
        max_slope_degrees: 45.,
        seed: 42,
    };
    let species = [VegetationSpecies {
        id: 1,
        weight: 1.,
        scale: [0.8, 1.2],
    }];
    let lod = VegetationLod::new(
        10.,
        f64::from(side) / 2. + 10.,
        f64::from(side) + 20.,
        0.3,
        7,
    )?;
    let surface = |_: f64, _: f64| {
        Ok(Some(VegetationSurface {
            height: 0.,
            normal: [0., 1., 0.],
            density: 1.,
        }))
    };
    let instances = scatter_vegetation(
        settings,
        VegetationRegion {
            min: [-side / 2; 2],
            max: [side / 2; 2],
        },
        &species,
        surface,
    )?;
    let observers = [[0., 0.], [20., 10.]];
    let start = Instant::now();
    let mut expected = Vec::new();
    for _ in 0..iterations {
        expected = instances
            .iter()
            .copied()
            .filter(|item| lod.visible(item, &observers).unwrap())
            .collect();
        black_box(&expected);
    }
    let individual = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for _ in 0..iterations {
        let actual = lod.filter(&instances, &observers)?;
        if actual != expected {
            return Err("Vegetation filter results differ".into());
        }
        black_box(actual);
    }
    let batch = start.elapsed().as_secs_f64() * 1000.;
    let mut stream = VegetationStream::new(settings, species.to_vec(), lod, 8, 256)?;
    let start = Instant::now();
    stream.update(&observers, surface)?;
    let generation = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let update = stream.update(&observers, surface)?;
    let reuse = start.elapsed().as_secs_f64() * 1000.;
    if !update.loaded.is_empty() {
        return Err("Unexpected chunk regeneration".into());
    }
    let mut budgeted = VegetationStream::new(settings, species.to_vec(), lod, 8, 256)?;
    let start = Instant::now();
    let mut updates = 0;
    loop {
        let update = budgeted.update_budgeted(&observers, 2, surface)?;
        updates += 1;
        if update.loaded.len() > 2 {
            return Err("Generation budget exceeded".into());
        }
        if update.pending == 0 {
            break;
        }
        if updates > 256 {
            return Err("Budgeted generation did not converge".into());
        }
    }
    let budgeted_ms = start.elapsed().as_secs_f64() * 1000.;
    if budgeted.chunks() != stream.chunks() {
        return Err("Budgeted chunks differ".into());
    }
    let metrics = budgeted.metrics();
    eprintln!("budgeted_updates={updates} budgeted_ms={budgeted_ms:.3} resident_chunks={} resident_instances={} instance_capacity_bytes={}",
        metrics.resident_chunks, metrics.resident_instances, metrics.instance_capacity_bytes);
    let mut scene = gana_core::Scene::default();
    let mesh = gana_core::Mesh::new(
        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        vec![[0, 1, 2]],
    )?;
    let mesh = scene.add_asset(gana_core::MeshAsset::new("Plant".into(), mesh)?)?;
    let binding = gana_runtime::VegetationRenderBinding {
        species: 1,
        mesh,
        material: None,
    };
    let mut batcher = gana_runtime::RenderBatcher::default();
    let start = Instant::now();
    let mut batches = Vec::new();
    for _ in 0..iterations {
        batches = batcher.build_vegetation(&scene, &instances, &[binding], 1024)?;
        black_box(&batches);
    }
    let batching = start.elapsed().as_secs_f64() * 1000.;
    let mut tracker = gana_runtime::InstanceUploadTracker::default();
    tracker.update(&batches);
    if !tracker.update(&batches).is_empty() {
        return Err("Unchanged vegetation was uploaded".into());
    }
    println!("{{\"instances\":{},\"iterations\":{iterations},\"individual_ms\":{individual:.3},\"batch_ms\":{batch:.3},\"generation_ms\":{generation:.3},\"reuse_ms\":{reuse:.3},\"render_batch_ms\":{batching:.3}}}", instances.len());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
