//! Synthetic, disk-backed world streaming benchmark.
use gana_core::{CellCoord, Scene, SceneObject, Transform};
use gana_runtime::{StreamConfig, StreamedWorld, WorldBundle};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const CELL_SIZE: f64 = 32.;
const MAX_UPDATE_SAMPLES: usize = 65_536;

struct TempWorld(PathBuf);

impl TempWorld {
    fn create() -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("gana-traversal-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scene(side: u32, objects: u32) -> Scene {
    let mut scene = Scene::default();
    for z in 0..side {
        for x in 0..side {
            for index in 0..objects {
                let id = u64::from((z * side + x) * objects + index) + 1;
                scene.objects.push(SceneObject {
                    id,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Object {id}"),
                    transform: Transform {
                        position: [
                            (f64::from(x) * CELL_SIZE + 8. + f64::from(index % 8) * 2.) as f32,
                            0.,
                            (f64::from(z) * CELL_SIZE + 8. + f64::from(index / 8 % 8) * 2.) as f32,
                        ],
                        ..Default::default()
                    },
                });
            }
        }
    }
    scene
}

fn percentile(samples: &mut [Duration], percent: usize) -> Duration {
    if samples.is_empty() {
        return Duration::ZERO;
    }
    samples.sort_unstable();
    let rank = (samples.len() * percent).div_ceil(100).max(1);
    samples[rank.min(samples.len()) - 1]
}

fn run() -> Result<(), String> {
    let mut side = 12u32;
    let mut objects = 4u32;
    let mut budget_kib = 1024u64;
    let mut serialized_budget_kib: Option<u64> = None;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("Missing value for {flag}"))?;
        match flag.as_str() {
            "--side" => side = value.parse().map_err(|_| "Invalid side")?,
            "--objects" => objects = value.parse().map_err(|_| "Invalid object count")?,
            "--budget-kib" => budget_kib = value.parse().map_err(|_| "Invalid budget")?,
            "--serialized-budget-kib" => {
                serialized_budget_kib =
                    Some(value.parse().map_err(|_| "Invalid serialized budget")?)
            }
            _ => return Err(format!("Unknown option {flag}")),
        }
    }
    if !(1..=64).contains(&side)
        || !(1..=64).contains(&objects)
        || budget_kib == 0
        || serialized_budget_kib == Some(0)
    {
        return Err("Use side and objects in 1..=64 and a positive budget".into());
    }
    let budget = budget_kib.checked_mul(1024).ok_or("Budget overflow")?;
    let serialized_budget = serialized_budget_kib
        .map(|kib| kib.checked_mul(1024).ok_or("Serialized budget overflow"))
        .transpose()?;
    let temp = TempWorld::create()?;
    let bundle = WorldBundle::export_new(temp.0.join("bundle"), &scene(side, objects), CELL_SIZE)?;
    let config = StreamConfig {
        load_distance: 0.,
        unload_distance: 36.,
        max_resident: 9,
        max_in_flight: 4,
    };
    let mut world = StreamedWorld::with_memory_budget(bundle, config, budget)?;
    world.set_budgets(serialized_budget, Some(budget))?;
    let start = Instant::now();
    let mut updates = Vec::new();
    let mut update_count = 0usize;
    let mut loads = Vec::new();
    let mut unloaded = 0usize;
    let mut peak_bytes = 0u64;
    let mut peak_serialized = 0u64;
    let mut peak_excluded = 0usize;
    let mut budget_rejected = 0usize;
    for z in 0..side {
        for step in 0..side {
            let x = if z % 2 == 0 { step } else { side - 1 - step };
            let cell = CellCoord {
                x: x as i32,
                z: z as i32,
            };
            let observer = [f64::from(x) * CELL_SIZE + 8., f64::from(z) * CELL_SIZE + 8.];
            let deadline = Instant::now() + Duration::from_secs(5);
            while !world.cells().contains_key(&cell) {
                let tick = Instant::now();
                let update = world.update(observer)?;
                let duration = tick.elapsed();
                if updates.len() < MAX_UPDATE_SAMPLES {
                    updates.push(duration);
                } else {
                    updates[update_count % MAX_UPDATE_SAMPLES] = duration;
                }
                update_count += 1;
                if let Some((_, error)) = update.failed.first() {
                    return Err(format!("Cell load failed: {error}"));
                }
                loads.extend(
                    update
                        .load_latencies
                        .into_iter()
                        .map(|(_, duration)| duration),
                );
                unloaded += update.unloaded.len();
                budget_rejected += update.budget_rejected.len();
                peak_bytes = peak_bytes.max(world.resident_estimated_bytes());
                peak_serialized = peak_serialized.max(world.resident_serialized_bytes());
                peak_excluded = peak_excluded.max(world.budget_excluded().len());
                if world.budget_excluded().contains(&cell) {
                    return Err(format!("Cell {cell:?} exceeds the memory budget"));
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "Timed out at {cell:?}, diagnostics {:?}",
                        world.diagnostics()
                    ));
                }
                std::thread::sleep(Duration::from_micros(100));
            }
        }
    }
    let elapsed = start.elapsed();
    let update_p95 = percentile(&mut updates, 95).as_nanos();
    let load_p95 = percentile(&mut loads, 95).as_micros();
    let streaming = world.stream_metrics();
    if streaming.loaded != loads.len() as u64
        || streaming.unloaded != unloaded as u64
        || streaming.budget_rejected != budget_rejected as u64
        || streaming.updates != update_count as u64
    {
        return Err("Streaming metrics disagree with traversal results".into());
    }
    println!(
        concat!(
            "GANA_BENCH {{\"workload\":{{\"side\":{},\"objects_per_cell\":{},\"budget_bytes\":{},\"serialized_budget_bytes\":{}}},",
            "\"loads\":{},\"unloads\":{},",
            "\"streaming\":{{\"submitted\":{},\"cancelled\":{},\"failed\":{},\"budget_rejected\":{},",
            "\"peak_serialized_bytes\":{},\"peak_excluded_cells\":{},",
            "\"recent_samples\":{},\"recent_load_p50_us\":{},\"recent_load_p95_us\":{},\"recent_load_max_us\":{}}},",
            "\"metrics\":{{",
            "\"elapsed\":{{\"value\":{:.3},\"unit\":\"ms\",\"direction\":\"lower\"}},",
            "\"update_p95\":{{\"value\":{},\"unit\":\"ns\",\"direction\":\"lower\"}},",
            "\"load_p95\":{{\"value\":{},\"unit\":\"us\",\"direction\":\"lower\"}},",
            "\"peak_memory\":{{\"value\":{},\"unit\":\"bytes\",\"direction\":\"lower\"}}}}}}"
        ),
        side,
        objects,
        budget,
        serialized_budget.map_or_else(|| "null".to_string(), |bytes| bytes.to_string()),
        loads.len(),
        unloaded,
        streaming.submitted,
        streaming.cancelled,
        streaming.failed,
        streaming.budget_rejected,
        peak_serialized,
        peak_excluded,
        streaming.latency_samples,
        streaming.latency_p50.as_micros(),
        streaming.latency_p95.as_micros(),
        streaming.latency_max.as_micros(),
        elapsed.as_secs_f64() * 1000.,
        update_p95,
        load_p95,
        peak_bytes
    );
    world.shutdown()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_percentile_handles_empty_and_unsorted_samples() {
        assert_eq!(percentile(&mut [], 95), Duration::ZERO);
        let mut samples = [4, 1, 3, 2].map(Duration::from_millis);
        assert_eq!(percentile(&mut samples, 50), Duration::from_millis(2));
        assert_eq!(percentile(&mut samples, 95), Duration::from_millis(4));
    }

    #[test]
    fn synthetic_scene_has_stable_unique_objects() {
        let scene = scene(3, 4);
        assert_eq!(scene.objects.len(), 36);
        assert_eq!(scene.objects.last().unwrap().id, 36);
    }
}
