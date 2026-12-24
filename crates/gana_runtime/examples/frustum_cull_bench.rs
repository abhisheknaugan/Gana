//! Synthetic CPU benchmark for runtime static-mesh frustum batching.
use gana_core::{Mesh, MeshAsset, Scene, SceneObject, Transform};
use gana_runtime::{RenderBatcher, ViewFrustum};
use std::time::{Duration, Instant};

fn percentile(samples: &mut [Duration], percent: usize) -> Duration {
    samples.sort_unstable();
    let rank = (samples.len() * percent).div_ceil(100).max(1);
    samples[rank.min(samples.len()) - 1]
}

fn median(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    let middle = samples.len() / 2;
    if samples.len().is_multiple_of(2) {
        (samples[middle - 1] + samples[middle]) / 2
    } else {
        samples[middle]
    }
}

fn build_scene(side: u32) -> Result<Scene, String> {
    let mut scene = Scene::default();
    let mesh = Mesh::new(
        vec![[-0.01, -0.01, 0.], [0.01, -0.01, 0.], [0., 0.01, 0.]],
        vec![[0, 1, 2]],
    )?;
    let mesh = scene.add_asset(MeshAsset::new("frustum benchmark triangle".into(), mesh)?)?;
    let spacing = 4. / f64::from(side);
    for y in 0..side {
        for x in 0..side {
            let id = u64::from(y) * u64::from(side) + u64::from(x) + 1;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: format!("Benchmark object {id}"),
                transform: Transform {
                    position: [
                        ((f64::from(x) + 0.5) * spacing - 2.) as f32,
                        ((f64::from(y) + 0.5) * spacing - 2.) as f32,
                        0.,
                    ],
                    ..Transform::default()
                },
            });
        }
    }
    Ok(scene)
}

fn run() -> Result<(), String> {
    let mut side = 100_u32;
    let mut samples = 31_usize;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag.as_str() {
            "--side" => side = value.parse().map_err(|_| "Invalid side")?,
            "--samples" => samples = value.parse().map_err(|_| "Invalid sample count")?,
            _ => return Err(format!("Unknown option {flag}")),
        }
    }
    if !(10..=512).contains(&side) || !(5..=101).contains(&samples) {
        return Err("Use --side in 10..=512 and --samples in 5..=101".into());
    }
    let scene = build_scene(side)?;
    let object_count = scene.objects.len();
    let frustum = ViewFrustum::from_view_projection([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ])?;
    let camera = [0.; 3];
    let mut plain_batcher = RenderBatcher::default();
    let mut culled_batcher = RenderBatcher::default();
    let plain = plain_batcher.build(&scene, camera, |_| true, 1024)?;
    let (visible, stats) =
        culled_batcher.build_in_frustum_with_stats(&scene, camera, &frustum, 1024)?;
    if stats.tested_objects != object_count
        || stats.culled_objects + stats.visible_instances != object_count
        || stats.draw_batches != visible.len()
        || plain
            .iter()
            .map(|batch| batch.instances.len())
            .sum::<usize>()
            != object_count
    {
        return Err(format!(
            "Benchmark workload counts disagree: objects={object_count}, culling={stats:?}"
        ));
    }

    // Warm both paths before recording independent CPU build durations.
    for _ in 0..3 {
        plain_batcher.build(&scene, camera, |_| true, 1024)?;
        culled_batcher.build_in_frustum_with_stats(&scene, camera, &frustum, 1024)?;
    }
    let mut plain_samples = Vec::with_capacity(samples);
    let mut culled_samples = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start = Instant::now();
        let batches = plain_batcher.build(&scene, camera, |_| true, 1024)?;
        plain_samples.push(start.elapsed());
        if batches
            .iter()
            .map(|batch| batch.instances.len())
            .sum::<usize>()
            != object_count
        {
            return Err("Unculled benchmark lost scene instances".into());
        }

        let start = Instant::now();
        let (batches, measured) =
            culled_batcher.build_in_frustum_with_stats(&scene, camera, &frustum, 1024)?;
        culled_samples.push(start.elapsed());
        if measured != stats
            || batches
                .iter()
                .map(|batch| batch.instances.len())
                .sum::<usize>()
                != stats.visible_instances
        {
            return Err("Frustum benchmark workload changed between samples".into());
        }
    }
    let plain_p50 = median(&mut plain_samples);
    let plain_p95 = percentile(&mut plain_samples, 95);
    let culled_p50 = median(&mut culled_samples);
    let culled_p95 = percentile(&mut culled_samples, 95);
    let culled_ratio = stats.culled_objects as f64 / object_count as f64;
    println!(
        "Runtime frustum batching -- {object_count} objects, {} visible, {} culled, {} batches; unculled CPU p50 {:.3} ms p95 {:.3} ms; culled CPU p50 {:.3} ms p95 {:.3} ms",
        stats.visible_instances,
        stats.culled_objects,
        stats.draw_batches,
        plain_p50.as_secs_f64() * 1000.,
        plain_p95.as_secs_f64() * 1000.,
        culled_p50.as_secs_f64() * 1000.,
        culled_p95.as_secs_f64() * 1000.,
    );
    println!(
        "GANA_FRUSTUM_PROFILE {{\"version\":1,\"side\":{side},\"objects\":{object_count},\"tested\":{},\"visible\":{},\"culled\":{},\"culled_ratio\":{culled_ratio:.6},\"batches\":{},\"samples\":{samples},\"unculled_cpu_p50_ms\":{:.6},\"unculled_cpu_p95_ms\":{:.6},\"culled_cpu_p50_ms\":{:.6},\"culled_cpu_p95_ms\":{:.6},\"gpu\":null}}",
        stats.tested_objects,
        stats.visible_instances,
        stats.culled_objects,
        stats.draw_batches,
        plain_p50.as_secs_f64() * 1000.,
        plain_p95.as_secs_f64() * 1000.,
        culled_p50.as_secs_f64() * 1000.,
        culled_p95.as_secs_f64() * 1000.,
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
