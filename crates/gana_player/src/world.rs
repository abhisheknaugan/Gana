//! Standalone inspection of a packaged, asynchronously streamed world.
use gana_core::Scene;
use gana_runtime::{
    StreamConfig, StreamedWorld, WorldBundle, WorldDiagnostics, WorldStreamOptions,
};
use std::path::Path;

pub fn stream_config() -> StreamConfig {
    StreamConfig {
        load_distance: 256.,
        unload_distance: 320.,
        max_resident: 32,
        max_in_flight: 4,
    }
}

pub fn stream_options() -> WorldStreamOptions {
    WorldStreamOptions {
        serialized_cell_bytes: Some(256 * 1024 * 1024),
        estimated_cell_bytes: Some(512 * 1024 * 1024),
        terrain_cache_bytes: Some(128 * 1024 * 1024),
    }
}

/// A read-only presentation snapshot. Cell IO stays in the runtime's worker.
pub struct WorldPreview {
    world: StreamedWorld,
    scene: Scene,
    dirty: bool,
}

impl WorldPreview {
    pub fn open(path: &Path) -> Result<Self, String> {
        let world = StreamedWorld::with_options(
            WorldBundle::open(path)?,
            stream_config(),
            stream_options(),
            None,
        )?;
        let scene = world.snapshot()?;
        Ok(Self {
            world,
            scene,
            dirty: false,
        })
    }

    /// Refresh the snapshot only when residency changes.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<bool, String> {
        let update = self.world.update(observer)?;
        self.dirty |= !update.loaded.is_empty() || !update.unloaded.is_empty();
        if let Some((cell, error)) = update.failed.first() {
            return Err(format!("World cell ({}, {}): {error}", cell.x, cell.z));
        }
        let changed = self.dirty;
        if changed {
            self.scene = self.world.snapshot()?;
            self.dirty = false;
        }
        Ok(changed)
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }
    pub fn diagnostics(&self) -> WorldDiagnostics {
        self.world.diagnostics()
    }
    pub fn start_position(&self) -> [f32; 3] {
        self.scene.player_start.map_or([0., 5., 0.], |s| {
            let mut position = s.position;
            position[1] += 1.6;
            position
        })
    }
}

pub fn check_route(path: &Path, observers: &[[f64; 2]]) -> Result<(), String> {
    let stops: Vec<_> = observers
        .iter()
        .map(|&observer| gana_runtime::WorldTraversalStop {
            observer,
            required_cells: vec![],
            required_objects: vec![],
        })
        .collect();
    let report = gana_runtime::verify_world_traversal(
        WorldBundle::open(path)?,
        stream_config(),
        stream_options(),
        &stops,
        std::time::Duration::from_secs(10),
        true,
        None,
    )?;
    for stop in &report.stops {
        println!(
            "World stop ({}, {}): {} cells, {} bytes, {} excluded, {} errors",
            stop.observer[0],
            stop.observer[1],
            stop.resident_cells,
            stop.peak_estimated_bytes,
            stop.budget_excluded,
            stop.errors.len()
        );
        for error in &stop.errors {
            eprintln!("{error}");
        }
    }
    if !report.is_valid() || report.stops.iter().any(|s| s.budget_excluded != 0) {
        return Err("World traversal failed or exceeded the streaming budget".into());
    }
    Ok(())
}
