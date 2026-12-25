//! Synthetic disk-backed comparison of full loads and terrain revision reuse.
use gana_core::{CellCoord, HeightField, Scene, TerrainAsset};
use gana_runtime::{WorldCellStore, WorldTerrainCache};
use std::{
    hint::black_box,
    path::PathBuf,
    time::{Instant, SystemTime},
};

struct TempWorld(PathBuf);
impl Drop for TempWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let cells: usize = args
        .next()
        .map_or(Ok(4), |s| s.parse().map_err(|_| "Invalid cell count"))?;
    let side: usize = args
        .next()
        .map_or(Ok(33), |s| s.parse().map_err(|_| "Invalid terrain size"))?;
    let passes: usize = args
        .next()
        .map_or(Ok(5), |s| s.parse().map_err(|_| "Invalid pass count"))?;
    if !(1..=32).contains(&cells)
        || !(2..=257).contains(&side)
        || !(1..=100).contains(&passes)
        || args.next().is_some()
    {
        return Err("Use cells 1..32, terrain side 2..257 and passes 1..100".into());
    }
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("gana-terrain-bench-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
    let temp = TempWorld(path);
    let store = WorldCellStore::open(&temp.0)?;
    let mut coords = Vec::new();
    let mut budget = 0u64;
    for i in 0..cells {
        let cell = CellCoord { x: i as i32, z: 0 };
        // Vary heights so the workload does not collapse to a flat-field run.
        let heights = (0..side)
            .flat_map(|z| {
                (0..side)
                    .map(move |x| (x as f32 * 0.17 + i as f32).sin() * (z as f32 * 0.13).cos() * 8.)
            })
            .collect();
        let field = HeightField::new(side, side, 1., heights)?;
        let mesh = field.to_mesh()?.content_id();
        let mut scene = Scene::default();
        scene.add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })?;
        store.save_bundle_new(cell, &scene)?;
        let bytes = store
            .terrain_reader(cell)?
            .ok_or("Expected bundled cell")?
            .entries()
            .next()
            .ok_or("Missing terrain")?
            .serialized_bytes;
        budget = budget.checked_add(bytes).ok_or("Cache budget overflow")?;
        coords.push(cell);
    }
    let start = Instant::now();
    for _ in 0..passes {
        for &cell in &coords {
            black_box(store.load_with_size(cell)?);
        }
    }
    let baseline_ms = start.elapsed().as_secs_f64() * 1000.;
    let mut cache = WorldTerrainCache::new(budget)?;
    let start = Instant::now();
    for &cell in &coords {
        black_box(cache.load(&store, cell, &|| false)?);
    }
    let fill_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for _ in 0..passes {
        for &cell in &coords {
            black_box(cache.load(&store, cell, &|| false)?);
        }
    }
    let reuse_ms = start.elapsed().as_secs_f64() * 1000.;
    let stats = cache.stats();
    if stats.reused_documents != (cells * passes) as u64 || stats.documents_read != cells as u64 {
        return Err("Unexpected terrain cache results".into());
    }
    println!("{{\"cells\":{cells},\"terrain_side\":{side},\"passes\":{passes},\"cache_budget_bytes\":{budget},\"baseline_ms\":{baseline_ms:.3},\"cache_fill_ms\":{fill_ms:.3},\"cache_reuse_ms\":{reuse_ms:.3},\"reused_documents\":{},\"documents_read_into_cache\":{}}}", stats.reused_documents, stats.documents_read);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
