//! Synthetic CPU benchmark for runtime static-mesh frustum batching.
use gana_core::{Mesh, MeshAsset, Scene, SceneObject, Transform, WorldTransformCache};
use gana_runtime::{InstanceUploadTracker, RenderBatcher, ViewFrustum};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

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

fn view_at(x: f32) -> Result<ViewFrustum, String> {
    ViewFrustum::from_view_projection([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., -x, 0., 0., 1.,
    ])
}

fn linear_visible(
    scene: &Scene,
    view: &ViewFrustum,
    cache: &mut WorldTransformCache,
) -> Result<HashSet<u64>, String> {
    let transforms = cache.resolve(scene)?;
    let bounds = scene
        .assets
        .first()
        .ok_or("Missing benchmark mesh")?
        .mesh
        .bounds();
    Ok(scene
        .objects
        .iter()
        .zip(transforms.iter().copied())
        .filter_map(|(object, world)| view.intersects_bounds(bounds, world).then_some(object.id))
        .collect())
}

fn run() -> Result<(), String> {
    let mut side = 100_u32;
    let mut samples = 31_usize;
    let mut view_mode = String::from("stationary");
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag.as_str() {
            "--side" => side = value.parse().map_err(|_| "Invalid side")?,
            "--samples" => samples = value.parse().map_err(|_| "Invalid sample count")?,
            "--view" => view_mode = value,
            _ => return Err(format!("Unknown option {flag}")),
        }
    }
    if !(10..=512).contains(&side)
        || !(5..=101).contains(&samples)
        || !matches!(view_mode.as_str(), "stationary" | "moving")
    {
        return Err(
            "Use --side in 10..=512, --samples in 5..=101 and --view stationary or moving".into(),
        );
    }
    let scene = build_scene(side)?;
    let object_count = scene.objects.len();
    let offsets: &[f32] = if view_mode == "moving" {
        &[0., -0.25, 0.25]
    } else {
        &[0.]
    };
    let views: Vec<_> = offsets
        .iter()
        .map(|&x| Ok((x, view_at(x)?)))
        .collect::<Result<_, String>>()?;
    let mut plain_batcher = RenderBatcher::default();
    let mut culled_batcher = RenderBatcher::default();
    let mut linear_batcher = RenderBatcher::default();
    let mut linear_transforms = WorldTransformCache::default();
    let mut expected = Vec::with_capacity(views.len());
    let mut cold_indexed = Duration::ZERO;
    for &(x, frustum) in &views {
        let camera = [x, 0., 0.];
        let plain = plain_batcher.build(&scene, camera, |_| true, 1024)?;
        let start = Instant::now();
        let (visible, stats) =
            culled_batcher.build_in_frustum_with_stats(&scene, camera, &frustum, 1024)?;
        if expected.is_empty() {
            cold_indexed = start.elapsed();
        }
        if stats.tested_objects != stats.broadphase_candidates
            || stats.broadphase_candidates + stats.broadphase_rejected != object_count
            || stats.culled_objects + stats.visible_instances != stats.broadphase_candidates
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
        expected.push(stats);
    }

    // Warm both paths before recording independent CPU build durations.
    for index in 0..(3 * views.len()) {
        let (x, frustum) = views[index % views.len()];
        let camera = [x, 0., 0.];
        plain_batcher.build(&scene, camera, |_| true, 1024)?;
        culled_batcher.build_in_frustum_with_stats(&scene, camera, &frustum, 1024)?;
    }
    let mut plain_samples = Vec::with_capacity(samples);
    let mut culled_samples = Vec::with_capacity(samples);
    let mut linear_samples = Vec::with_capacity(samples);
    let mut full_transform_samples = Vec::with_capacity(samples);
    let mut cached_transform_samples = Vec::with_capacity(samples);
    let mut transform_cache = WorldTransformCache::default();
    transform_cache.resolve(&scene)?;
    for index in 0..samples {
        let view_index = index % views.len();
        let (x, frustum) = views[view_index];
        let camera = [x, 0., 0.];
        let stats = expected[view_index];
        let start = Instant::now();
        let full_world = scene.world_transforms()?;
        full_transform_samples.push(start.elapsed());
        let start = Instant::now();
        let cached_world = transform_cache.resolve(&scene)?;
        cached_transform_samples.push(start.elapsed());
        if full_world.as_slice() != cached_world.as_ref() {
            return Err("Cached and full world transforms disagree".into());
        }
        drop(full_world);
        let start = Instant::now();
        let ids = linear_visible(&scene, &frustum, &mut linear_transforms)?;
        let linear = linear_batcher.build(&scene, camera, |id| ids.contains(&id), 1024)?;
        linear_samples.push(start.elapsed());
        let linear_ids: HashSet<_> = linear
            .iter()
            .flat_map(|b| b.instances.iter().map(|i| i.object))
            .collect();
        if linear_ids != ids || ids.len() != stats.visible_instances {
            return Err("Linear visibility disagrees with indexed output".into());
        }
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
        let indexed_ids: HashSet<_> = batches
            .iter()
            .flat_map(|b| b.instances.iter().map(|i| i.object))
            .collect();
        if indexed_ids != linear_ids {
            return Err("Indexed and linear visible object IDs disagree".into());
        }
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
    let (x, frustum) = views[0];
    let mut upload_batches =
        culled_batcher.build_in_frustum(&scene, [x, 0., 0.], &frustum, 1024)?;
    let mut uploads = InstanceUploadTracker::default();
    uploads.update(&upload_batches);
    let mut unchanged_samples = Vec::with_capacity(samples);
    let mut changed_samples = Vec::with_capacity(samples);
    for index in 0..samples {
        let start = Instant::now();
        let updates = uploads.update(&upload_batches);
        unchanged_samples.push(start.elapsed());
        if !updates.is_empty() {
            return Err("Unchanged upload unexpectedly produced updates".into());
        }
        upload_batches[0].instances[0].world.translation[0] = index as f32 + 10.;
        let start = Instant::now();
        let updates = uploads.update(&upload_batches);
        changed_samples.push(start.elapsed());
        if updates.len() != 1 {
            return Err("Sparse upload did not produce exactly one update".into());
        }
    }
    println!(
        "Instance tracking CPU unchanged p50 {:.3} ms, one changed slot p50 {:.3} ms",
        median(&mut unchanged_samples).as_secs_f64() * 1000.,
        median(&mut changed_samples).as_secs_f64() * 1000.
    );
    println!(
        "World transform CPU full p50 {:.3} ms, cached p50 {:.3} ms",
        median(&mut full_transform_samples).as_secs_f64() * 1000.,
        median(&mut cached_transform_samples).as_secs_f64() * 1000.
    );
    let plain_p50 = median(&mut plain_samples);
    let plain_p95 = percentile(&mut plain_samples, 95);
    let culled_p50 = median(&mut culled_samples);
    let culled_p95 = percentile(&mut culled_samples, 95);
    let linear_p50 = median(&mut linear_samples);
    let linear_p95 = percentile(&mut linear_samples, 95);
    println!(
        "Linear bounds and matching batch CPU p50 {:.3} ms p95 {:.3} ms",
        linear_p50.as_secs_f64() * 1000.,
        linear_p95.as_secs_f64() * 1000.
    );
    let stats = expected[0];
    let rejected_objects = stats.broadphase_rejected + stats.culled_objects;
    let culled_ratio = rejected_objects as f64 / object_count as f64;
    let visible_min = expected
        .iter()
        .map(|stats| stats.visible_instances)
        .min()
        .unwrap();
    let visible_max = expected
        .iter()
        .map(|stats| stats.visible_instances)
        .max()
        .unwrap();
    println!(
        "Runtime frustum batching ({view_mode}) -- {object_count} objects, first view {} visible, {rejected_objects} rejected ({} broadphase, {} bounds), {} batches; cold indexed {:.3} ms; unculled CPU p50 {:.3} ms p95 {:.3} ms; indexed CPU p50 {:.3} ms p95 {:.3} ms",
        stats.visible_instances,
        stats.broadphase_rejected,
        stats.culled_objects,
        stats.draw_batches,
        cold_indexed.as_secs_f64() * 1000.,
        plain_p50.as_secs_f64() * 1000.,
        plain_p95.as_secs_f64() * 1000.,
        culled_p50.as_secs_f64() * 1000.,
        culled_p95.as_secs_f64() * 1000.,
    );
    println!(
        "GANA_FRUSTUM_PROFILE {{\"version\":3,\"view\":\"{view_mode}\",\"side\":{side},\"objects\":{object_count},\"tested\":{},\"candidates\":{},\"visible\":{},\"visible_min\":{visible_min},\"visible_max\":{visible_max},\"culled\":{rejected_objects},\"broadphase_rejected\":{},\"bounds_rejected\":{},\"culled_ratio\":{culled_ratio:.6},\"batches\":{},\"samples\":{samples},\"cold_indexed_ms\":{:.6},\"unculled_cpu_p50_ms\":{:.6},\"unculled_cpu_p95_ms\":{:.6},\"indexed_cpu_p50_ms\":{:.6},\"indexed_cpu_p95_ms\":{:.6},\"gpu\":null}}",
        stats.tested_objects,
        stats.broadphase_candidates,
        stats.visible_instances,
        stats.broadphase_rejected,
        stats.culled_objects,
        stats.draw_batches,
        cold_indexed.as_secs_f64() * 1000.,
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
