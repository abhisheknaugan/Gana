//! Standalone inspection of a packaged, asynchronously streamed world.
use gana_core::Scene;
use gana_runtime::{
    StreamConfig, StreamedWorld, WorldBundle, WorldDiagnostics, WorldStreamOptions,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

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
    root: PathBuf,
    world: StreamedWorld,
    scene: Scene,
    dirty: bool,
    residency_generation: u64,
}

impl WorldPreview {
    pub fn open(path: &Path) -> Result<Self, String> {
        let root = path.canonicalize().map_err(|e| e.to_string())?;
        let world = StreamedWorld::with_asset_caches(
            WorldBundle::open(path)?,
            stream_config(),
            stream_options(),
            None,
            gana_runtime::WorldMeshCacheBudget {
                serialized_bytes: 64 * 1024 * 1024,
                estimated_bytes: 128 * 1024 * 1024,
            },
        )?;
        let scene = world.snapshot()?;
        Ok(Self {
            root,
            world,
            scene,
            dirty: false,
            residency_generation: 0,
        })
    }

    fn poll_residency(&mut self, observer: [f64; 2]) -> Result<(), String> {
        self.poll_residency_observers(&[observer])
    }

    fn poll_residency_observers(&mut self, observers: &[[f64; 2]]) -> Result<(), String> {
        self.poll_residency_pinned(observers, &BTreeSet::new())
    }

    fn poll_residency_pinned(
        &mut self,
        observers: &[[f64; 2]],
        pinned: &BTreeSet<gana_core::CellCoord>,
    ) -> Result<(), String> {
        let update = self.world.update_observers_pinned(observers, pinned)?;
        self.dirty |= !update.loaded.is_empty() || !update.unloaded.is_empty();
        if let Some((cell, error)) = update.failed.first() {
            return Err(format!("World cell ({}, {}): {error}", cell.x, cell.z));
        }
        Ok(())
    }

    fn refresh_snapshot(&mut self) -> Result<bool, String> {
        let changed = self.dirty;
        if changed {
            self.scene = self.world.snapshot()?;
            self.dirty = false;
            self.residency_generation = self.residency_generation.saturating_add(1);
        }
        Ok(changed)
    }

    /// Refresh the snapshot only when residency changes.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<bool, String> {
        self.poll_residency(observer)?;
        self.refresh_snapshot()
    }

    fn missing_near(&self, position: [f64; 2]) -> Result<Vec<gana_core::CellCoord>, String> {
        Ok(self
            .world
            .catalog()
            .near(position, 2.)?
            .into_iter()
            .filter(|cell| !self.world.cells().contains_key(cell))
            .collect())
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn residency_generation(&self) -> u64 {
        self.residency_generation
    }

    /// Return the catalog count and resident cells intersecting a probe's
    /// capture range. Cell identities are stable across snapshot rebuilds.
    pub fn reflection_probe_residency(
        &self,
        probe: gana_core::SceneReflectionProbe,
    ) -> Result<(usize, Vec<gana_core::CellCoord>), String> {
        probe.validate()?;
        let cells = self.world.catalog().near(
            [f64::from(probe.center[0]), f64::from(probe.center[2])],
            f64::from(probe.clip[1]),
        )?;
        let count = cells.len();
        let mut resident: Vec<_> = cells
            .into_iter()
            .filter(|cell| self.world.cells().contains_key(cell))
            .collect();
        resident.sort_unstable();
        Ok((count, resident))
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn diagnostics(&self) -> WorldDiagnostics {
        self.world.diagnostics()
    }
    pub fn stream_metrics(&self) -> gana_runtime::WorldStreamMetrics {
        self.world.stream_metrics()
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

/// Gameplay for the static subset of a streamed world. Simulation waits while
/// requested cells are loading so the character cannot fall through them.
pub struct StreamedGame {
    preview: WorldPreview,
    origin: gana_core::WorldOrigin,
    pending_install: bool,
    graph_objects: gana_runtime::WorldGraphObjects,
    scene_generation: u64,
    body_owners: Vec<(u64, gana_core::CellCoord, usize)>,
}

/// Results from a physical out-and-back character walk in a streamed world.
#[derive(Debug, Default)]
pub struct WalkVerification {
    pub ticks: u64,
    pub waypoints_reached: usize,
    pub grounded_ticks: u64,
    pub origin_shifts: u64,
    pub scene_installs: u64,
    pub peak_resident_cells: usize,
    pub peak_estimated_cell_bytes: u64,
    pub distance_travelled: f64,
    pub peak_horizontal_speed: f64,
    pub hlod_selected_ticks: u64,
    pub peak_hlod_proxies: usize,
}

/// Results of a kinematic vehicle traversal against streamed scene collision.
#[derive(Debug, Default)]
pub struct VehicleVerification {
    pub ticks: u64,
    pub waypoints_reached: usize,
    pub grounded_ticks: u64,
    pub blocked_ticks: u64,
    pub origin_shifts: u64,
    pub scene_installs: u64,
    pub peak_resident_cells: usize,
    pub peak_estimated_cell_bytes: u64,
    pub distance_travelled: f64,
    pub peak_speed: f32,
    pub hlod_selected_ticks: u64,
    pub hlod_selected_rebased_ticks: u64,
    pub peak_hlod_proxies: usize,
}

/// Host-owned spatial effects that must move with a restored origin.
#[derive(Default)]
pub struct CheckpointEffects<'a> {
    pub particles: Option<&'a mut gana_runtime::SceneParticles>,
    pub audio: Option<&'a mut gana_runtime::SceneAudio>,
    pub listener_motion: Option<&'a mut gana_runtime::ListenerMotion>,
}

impl StreamedGame {
    pub fn world_root(&self) -> &Path {
        self.preview.root()
    }
    pub fn stream_metrics(&self) -> gana_runtime::WorldStreamMetrics {
        self.preview.stream_metrics()
    }
    pub(crate) fn hlod_snapshot(
        &self,
        session: &gana_runtime::PlaySession,
    ) -> crate::streamed_hlod::Snapshot {
        crate::streamed_hlod::Snapshot {
            key: self.hlod_key(),
            origin: self.origin,
            scene: session.scene().clone(),
            distant: None,
            cells: self
                .preview
                .world
                .cells()
                .iter()
                .map(|(&cell, scene)| (cell, scene.clone()))
                .collect(),
        }
    }

    /// Identifies the resident scene and coordinate frame used by render proxies.
    pub fn hlod_key(&self) -> crate::streamed_hlod::HlodKey {
        crate::streamed_hlod::HlodKey {
            generation: self.scene_generation,
            origin: self.origin.position(),
            distant: None,
        }
    }

    /// Quantize the camera so distant scenery is refreshed only on region changes.
    pub fn hlod_key_for_view(
        &self,
        camera: [f32; 3],
    ) -> Result<crate::streamed_hlod::HlodKey, String> {
        let world = self.origin.to_world(camera)?;
        let coord = |v: f64| -> Result<i32, String> {
            let region = (v / 128.).floor();
            if region < f64::from(i32::MIN) || region > f64::from(i32::MAX) {
                return Err("Distant HLOD camera is outside the supported world range".into());
            }
            Ok(region as i32)
        };
        let mut key = self.hlod_key();
        key.distant = Some(crate::streamed_hlod::DistantKey {
            region: gana_core::CellCoord {
                x: coord(world[0])?,
                z: coord(world[2])?,
            },
            height: coord(world[1])?,
            changes_generation: self.preview.world.changes_generation(),
        });
        Ok(key)
    }

    pub(crate) fn hlod_distant_snapshot(
        &self,
        session: &gana_runtime::PlaySession,
        camera: [f32; 3],
    ) -> Result<crate::streamed_hlod::Snapshot, String> {
        use crate::streamed_hlod::{DistantPlan, DISTANT_RANGE};
        let key = self.hlod_key_for_view(camera)?;
        let region = key.distant.expect("view key").region;
        let point = [
            (f64::from(region.x) + 0.5) * 128.,
            (f64::from(region.z) + 0.5) * 128.,
        ];
        let world = &self.preview.world;
        let changed: BTreeSet<_> = world
            .persistent_changes()
            .into_iter()
            .flat_map(|c| c.changed_cells())
            .collect();
        let mut candidates = Vec::new();
        for cell in world.catalog().near(point, DISTANT_RANGE)? {
            if world.cells().contains_key(&cell) || changed.contains(&cell) {
                continue;
            }
            let bounds = world
                .catalog()
                .coverage(cell)
                .ok_or("Missing world cell bounds")?;
            let dx = (bounds.min[0] - point[0])
                .max(0.)
                .max(point[0] - bounds.max[0]);
            let dz = (bounds.min[1] - point[1])
                .max(0.)
                .max(point[1] - bounds.max[1]);
            let distance = dx.hypot(dz);
            // Keep scenery beyond the gameplay unload radius, including quantization error.
            if (420. ..=DISTANT_RANGE).contains(&distance) {
                candidates.push((distance, cell));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let cells = candidates.into_iter().map(|(_, cell)| cell).collect();
        let mut snapshot = self.hlod_snapshot(session);
        snapshot.key = key;
        snapshot.distant = Some(DistantPlan {
            store: world.cell_store(),
            cells,
            camera,
        });
        Ok(snapshot)
    }

    /// Prepare render-only proxies for currently resident cells. Simulation
    /// continues to use the original scene and collision data.
    pub fn prepare_hlod(
        &self,
        session: &gana_runtime::PlaySession,
        bundle: &mut gana_runtime::WorldHlodBundle,
    ) -> Result<(Scene, gana_runtime::HlodTree), String> {
        let mut scene = session.scene().clone();
        let mut groups = Vec::new();
        for (&cell, source) in self.preview.world.cells() {
            if let Some(cell_groups) = bundle.load_cell_groups(cell, source, self.origin)? {
                for (asset, group) in cell_groups {
                    scene.add_asset(asset)?;
                    groups.push(group);
                }
            }
        }
        let tree = gana_runtime::HlodTree::new(&scene, &groups)?;
        Ok((scene, tree))
    }

    /// Start a layer stack from the currently installed world overrides.
    pub fn current_world_layers(&self) -> Result<gana_runtime::WorldChangeLayers, String> {
        self.preview.world.current_world_layers()
    }

    /// Read a layer stack without changing the live world.
    pub fn read_world_layers(
        &self,
        path: &Path,
    ) -> Result<gana_runtime::WorldChangeLayers, String> {
        self.preview.world.read_world_layers(path)
    }

    /// Resolve a batch on a worker against this world's source cells.
    pub fn validate_world_layers(
        &self,
        layers: &gana_runtime::WorldChangeLayers,
        edits: Vec<gana_runtime::WorldLayerEdit>,
    ) -> Result<gana_runtime::WorldLayerValidation, String> {
        self.preview.world.validate_world_layers(layers, edits)
    }

    fn update_layers(
        &mut self,
        update: impl FnOnce(&mut gana_runtime::StreamedWorld) -> Result<(), String>,
    ) -> Result<(), String> {
        let generation = self.preview.world.changes_generation();
        update(&mut self.preview.world)?;
        if self.preview.world.changes_generation() != generation {
            self.preview.dirty = true;
            self.pending_install = true;
        }
        Ok(())
    }

    /// Apply layer edits and update both histories. Sync before advancing play.
    pub fn edit_world_layers(
        &mut self,
        layers: &mut gana_runtime::WorldChangeLayers,
        history: &mut gana_runtime::WorldLayerHistory,
        transforms: &mut gana_runtime::WorldChangeHistory,
        edits: &[gana_runtime::WorldLayerEdit],
    ) -> Result<(), String> {
        self.update_layers(|world| world.edit_world_layers(layers, history, transforms, edits))
    }

    pub fn undo_world_layers(
        &mut self,
        layers: &mut gana_runtime::WorldChangeLayers,
        history: &mut gana_runtime::WorldLayerHistory,
        transforms: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<bool, String> {
        let mut changed = false;
        self.update_layers(|world| {
            changed = world.undo_world_layers(layers, history, transforms)?;
            Ok(())
        })?;
        Ok(changed)
    }

    pub fn redo_world_layers(
        &mut self,
        layers: &mut gana_runtime::WorldChangeLayers,
        history: &mut gana_runtime::WorldLayerHistory,
        transforms: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<bool, String> {
        let mut changed = false;
        self.update_layers(|world| {
            changed = world.redo_world_layers(layers, history, transforms)?;
            Ok(())
        })?;
        Ok(changed)
    }

    /// Install a worker result only if its source stack and live overrides still match.
    pub fn install_prepared_world_layers(
        &mut self,
        layers: &mut gana_runtime::WorldChangeLayers,
        prepared: gana_runtime::PreparedWorldLayers,
        history: &mut gana_runtime::WorldLayerHistory,
        transforms: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<(), String> {
        self.update_layers(|world| {
            world.install_prepared_layers_with_history(layers, prepared, history, transforms)
        })
    }

    /// Load a layer document and install its resolved collision at the next sync.
    pub fn load_world_layers(
        &mut self,
        path: &Path,
        layers: &mut gana_runtime::WorldChangeLayers,
        history: &mut gana_runtime::WorldLayerHistory,
        transforms: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<(), String> {
        let next = self.read_world_layers(path)?;
        self.update_layers(|world| world.replace_world_layers(layers, &next, transforms))?;
        *layers = next;
        history.clear();
        transforms.clear();
        Ok(())
    }

    /// Edit authored transforms in global coordinates. Call sync before advancing
    /// simulation so the resident collision snapshot is refreshed.
    pub fn edit_world_transforms(
        &mut self,
        history: &mut gana_runtime::WorldChangeHistory,
        updates: &[(gana_core::CellCoord, u64, gana_core::Transform)],
    ) -> Result<(), String> {
        self.preview.world.edit_world_transforms(history, updates)?;
        self.preview.dirty = true;
        self.pending_install = true;
        Ok(())
    }

    /// Undo a live world edit and schedule the collision snapshot refresh.
    pub fn undo_world_edit(
        &mut self,
        history: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<bool, String> {
        let changed = self.preview.world.undo_world_edit(history)?;
        self.preview.dirty |= changed;
        self.pending_install |= changed;
        Ok(changed)
    }

    /// Redo a live world edit and schedule the collision snapshot refresh.
    pub fn redo_world_edit(
        &mut self,
        history: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<bool, String> {
        let changed = self.preview.world.redo_world_edit(history)?;
        self.preview.dirty |= changed;
        self.pending_install |= changed;
        Ok(changed)
    }

    /// Save the current headless session and its active world overrides together.
    pub fn save_headless_checkpoint(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
    ) -> Result<(), String> {
        self.save_checkpoint(session, store, slot, world_id)
    }

    /// Save play state, origin and world overrides at a synchronized frame boundary.
    pub fn save_checkpoint(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
    ) -> Result<(), String> {
        self.wait_for_session(session)?;
        let empty = gana_runtime::WorldChanges::default();
        let changes = self.preview.world.persistent_changes().unwrap_or(&empty);
        session.save_game_checkpoint_with_origin(
            store,
            slot,
            world_id,
            changes,
            self.preview.world.catalog(),
            self.origin,
        )
    }

    /// Save layer metadata and resolved play state in the same atomic slot.
    pub fn save_checkpoint_with_layers(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        layers: &gana_runtime::WorldChangeLayers,
    ) -> Result<(), String> {
        self.wait_for_session(session)?;
        let empty = gana_runtime::WorldChanges::default();
        let changes = self.preview.world.persistent_changes().unwrap_or(&empty);
        if layers.resolved() != changes {
            return Err("World layers do not match the live checkpoint overrides".into());
        }
        session.save_layered_game_checkpoint_with_origin(
            store,
            slot,
            world_id,
            changes,
            self.preview.world.catalog(),
            self.origin,
            layers,
        )
    }

    /// Restore a layered or legacy checkpoint, committing the stack after validation.
    #[allow(clippy::too_many_arguments)]
    pub fn load_headless_checkpoint_with_layers(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: gana_runtime::SaveRecovery,
        history: &mut gana_runtime::WorldChangeHistory,
        layers: &mut Option<gana_runtime::WorldChangeLayers>,
        layer_history: Option<&mut gana_runtime::WorldLayerHistory>,
    ) -> Result<gana_runtime::LoadedGameSession, String> {
        self.load_layered_checkpoint(
            session,
            store,
            slot,
            world_id,
            recovery,
            history,
            layers,
            layer_history,
            None,
        )
    }

    /// Restore a layered checkpoint while coordinating live spatial effects.
    #[allow(clippy::too_many_arguments)]
    pub fn load_checkpoint_with_layers_and_effects(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: gana_runtime::SaveRecovery,
        history: &mut gana_runtime::WorldChangeHistory,
        layers: &mut Option<gana_runtime::WorldChangeLayers>,
        layer_history: Option<&mut gana_runtime::WorldLayerHistory>,
        effects: CheckpointEffects<'_>,
    ) -> Result<gana_runtime::LoadedGameSession, String> {
        self.load_layered_checkpoint(
            session,
            store,
            slot,
            world_id,
            recovery,
            history,
            layers,
            layer_history,
            Some(effects),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn load_layered_checkpoint(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: gana_runtime::SaveRecovery,
        history: &mut gana_runtime::WorldChangeHistory,
        layers: &mut Option<gana_runtime::WorldChangeLayers>,
        layer_history: Option<&mut gana_runtime::WorldLayerHistory>,
        effects: Option<CheckpointEffects<'_>>,
    ) -> Result<gana_runtime::LoadedGameSession, String> {
        let catalog = self.preview.world.catalog().clone();
        let (loaded, decoded_layers) =
            gana_runtime::PlaySession::read_layered_checkpoint_with_origin(
                store,
                slot,
                world_id,
                recovery,
                &catalog,
                |reader| self.preview.world.decode_world_layers_reader(reader),
                |_, _| Err("Checkpoint migration is unavailable".into()),
            )?;
        let world = &mut self.preview.world;
        let mut next_layers = None;
        let install = |changes: &gana_runtime::WorldChanges, position| {
            if let Some(decoded) = decoded_layers {
                if decoded.resolved() != changes {
                    return Err("Checkpoint layers do not match world overrides".into());
                }
                next_layers = Some(decoded);
            }
            world.validate_checkpoint_near(position, changes)?;
            world.replace_changes(changes.clone())
        };
        let loaded = match effects {
            Some(effects) => {
                let frame = gana_runtime::CheckpointFrame {
                    origin: &mut self.origin,
                    particles: effects.particles,
                    audio: effects.audio,
                    listener_motion: effects.listener_motion,
                };
                session.restore_prepared_streamed_checkpoint_with_origin(
                    loaded, &catalog, frame, install,
                )?
            }
            None => session.restore_prepared_headless_checkpoint_with_origin(
                loaded,
                &catalog,
                &mut self.origin,
                install,
            )?,
        };
        *layers = next_layers;
        self.preview.dirty = true;
        self.pending_install = true;
        self.body_owners.clear();
        history.clear();
        if let Some(history) = layer_history {
            history.clear();
        }
        Ok(loaded)
    }

    /// Restore a headless checkpoint and install its overlay before committing
    /// the session. The next sync rebuilds resident collision and presentation.
    pub fn load_headless_checkpoint(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: gana_runtime::SaveRecovery,
        history: &mut gana_runtime::WorldChangeHistory,
    ) -> Result<gana_runtime::LoadedGameSession, String> {
        let catalog = self.preview.world.catalog().clone();
        let world = &mut self.preview.world;
        let loaded = session.load_headless_game_checkpoint_with_origin(
            store,
            slot,
            world_id,
            recovery,
            &catalog,
            &mut self.origin,
            |_, _| Err("Checkpoint migration is unavailable".into()),
            |changes| world.replace_changes(changes.clone()),
        )?;
        self.preview.dirty = true;
        self.pending_install = true;
        self.body_owners.clear();
        history.clear();
        Ok(loaded)
    }

    /// Restore a live host at a frame boundary. Hold the audio output lock when
    /// passing audio. Call sync before advancing or presenting the next frame.
    #[allow(clippy::too_many_arguments)]
    pub fn load_checkpoint_with_effects(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        store: &gana_runtime::SaveStore,
        slot: &str,
        world_id: u128,
        recovery: gana_runtime::SaveRecovery,
        history: &mut gana_runtime::WorldChangeHistory,
        effects: CheckpointEffects<'_>,
    ) -> Result<gana_runtime::LoadedGameSession, String> {
        let catalog = self.preview.world.catalog().clone();
        let world = &mut self.preview.world;
        let frame = gana_runtime::CheckpointFrame {
            origin: &mut self.origin,
            particles: effects.particles,
            audio: effects.audio,
            listener_motion: effects.listener_motion,
        };
        let loaded = session.load_streamed_game_checkpoint_with_origin(
            store,
            slot,
            world_id,
            recovery,
            &catalog,
            frame,
            |_, _| Err("Checkpoint migration is unavailable".into()),
            |changes, position| {
                world.validate_checkpoint_near(position, changes)?;
                world.replace_changes(changes.clone())
            },
        )?;
        self.preview.dirty = true;
        self.pending_install = true;
        self.body_owners.clear();
        history.clear();
        Ok(loaded)
    }

    /// Walk along world X and return using the normal character controller.
    /// The caller chooses a distance contained within the authored world.
    pub fn verify_walk(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        distance: f64,
    ) -> Result<WalkVerification, String> {
        if !distance.is_finite() || !(1.0..=10_000.0).contains(&distance) {
            return Err("Walk distance must be between 1 and 10000 units".into());
        }
        let start = self.origin.to_world(session.character().position)?;
        let result = self.verify_walk_inner(
            session,
            &[[start[0] + distance, start[2]], [start[0], start[2]]],
            None,
            None,
        );
        session.input().clear();
        result
    }

    /// Visit every tile center of the generated reference fixture and return.
    pub fn verify_reference_grid(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        tiles_per_side: u32,
    ) -> Result<WalkVerification, String> {
        let route = self.reference_grid_route(session, tiles_per_side)?;
        let result = self.verify_walk_inner(session, &route, None, None);
        session.input().clear();
        result
    }

    /// Exercise streaming and collision at a specified travel speed. This uses
    /// the character controller as a speed probe and does not simulate a car.
    pub fn verify_reference_speed(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        tiles_per_side: u32,
        speed: f32,
        hlod: Option<&mut gana_runtime::WorldHlodBundle>,
        max_cell_bytes: Option<u64>,
    ) -> Result<WalkVerification, String> {
        if !speed.is_finite() || !(0.1..=100.).contains(&speed) {
            return Err("Traversal speed must be between 0.1 and 100 units per second".into());
        }
        if hlod.is_some() && session.graph_state().is_some() {
            return Err(
                "Streamed HLOD selection is unavailable for graph-controlled scenes".into(),
            );
        }
        if max_cell_bytes == Some(0) {
            return Err("Traversal cell memory budget must be positive".into());
        }
        let route = self.reference_grid_route(session, tiles_per_side)?;
        let previous_speed = session.character().config.speed;
        session.set_character_speed(speed)?;
        let result = self.verify_walk_inner(session, &route, hlod, max_cell_bytes);
        session.input().clear();
        session.set_character_speed(previous_speed)?;
        result
    }

    fn reference_grid_route(
        &self,
        session: &gana_runtime::PlaySession,
        tiles_per_side: u32,
    ) -> Result<Vec<[f64; 2]>, String> {
        if !(1..=10).contains(&tiles_per_side) {
            return Err("Reference grid must have 1 to 10 tiles per side".into());
        }
        let start = self.origin.to_world(session.character().position)?;
        if (start[0] - 500.).hypot(start[2] - 500.) > 0.05 {
            return Err("Reference grid requires the reference spawn at X 500, Z 500".into());
        }
        let mut route = Vec::new();
        for z in 0..tiles_per_side {
            for column in 0..tiles_per_side {
                let x = if z % 2 == 0 {
                    column
                } else {
                    tiles_per_side - 1 - column
                };
                if x != 0 || z != 0 {
                    route.push([500. + f64::from(x) * 1000., 500. + f64::from(z) * 1000.]);
                }
            }
        }
        if route.is_empty() {
            route.push([start[0] + 10., start[2]]);
        }
        let back: Vec<_> = route.iter().rev().skip(1).copied().collect();
        route.extend(back);
        route.push([start[0], start[2]]);
        Ok(route)
    }

    /// Drive the reference grid using the kinematic vehicle and streamed collision.
    /// Dynamic bodies are rejected because this verifier does not advance physics.
    pub fn verify_reference_vehicle(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        tiles_per_side: u32,
        speed: f32,
        max_cell_bytes: Option<u64>,
    ) -> Result<VehicleVerification, String> {
        self.verify_reference_vehicle_with_hlod(
            session,
            tiles_per_side,
            speed,
            None,
            max_cell_bytes,
        )
    }

    /// Optionally evaluate resident render proxies at the moving vehicle pose.
    /// Collision continues to use the source scene.
    pub fn verify_reference_vehicle_with_hlod(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        tiles_per_side: u32,
        speed: f32,
        mut hlod: Option<&mut gana_runtime::WorldHlodBundle>,
        max_cell_bytes: Option<u64>,
    ) -> Result<VehicleVerification, String> {
        use gana_runtime::{VehicleConfig, VehicleController, VehicleInput};
        if !speed.is_finite() || !(2. ..=100.).contains(&speed) || max_cell_bytes == Some(0) {
            return Err("Vehicle speed must be 2 to 100 and the memory budget positive".into());
        }
        if hlod.is_some() && session.graph_state().is_some() {
            return Err("Vehicle HLOD selection is unavailable for graph-controlled scenes".into());
        }
        let route = self.reference_grid_route(session, tiles_per_side)?;
        let config = VehicleConfig {
            forward_speed: speed,
            ..Default::default()
        };
        let start = self.origin.to_world(session.character().position)?;
        self.wait_for_position([start[0], start[2]])?;
        self.ensure_vehicle_static_scene()?;
        self.install_pending(session)?;
        self.wait_for_position([start[0], start[2]])?;
        let ground = session
            .raycast_scene(
                session.character().position,
                [0., -1., 0.],
                20.,
                false,
                None,
            )?
            .ok_or("Vehicle spawn has no ground")?;
        let mut position = ground.position;
        position[1] += config.half_extents[1] + config.clearance;
        let yaw = ((route[0][0] - start[0]) as f32).atan2((route[0][1] - start[2]) as f32);
        let mut vehicle = VehicleController::new(config, position, yaw, None)?;
        let initial_generation = self.scene_generation;
        let mut report = VehicleVerification::default();
        let mut hlod_tree: Option<(gana_runtime::HlodTree, u64, [f64; 3])> = None;
        let mut blocked_streak = 0;
        let mut previous = self.origin.to_world(position)?;
        let mut distance = 0.;
        let mut from = [start[0], start[2]];
        for target in &route {
            distance += (target[0] - from[0]).hypot(target[1] - from[1]);
            from = *target;
        }
        let limit = ((distance * 240. / f64::from(speed)).ceil() as u64).saturating_add(7200);
        if limit > 100_000_000 {
            return Err("Vehicle route exceeds the fixed tick budget".into());
        }
        while report.ticks < limit {
            let state = vehicle.state();
            let world = self.origin.to_world(state.position)?;
            let Some(target) = route.get(report.waypoints_reached) else {
                if report.grounded_ticks == 0 {
                    return Err("Vehicle never made ground contact".into());
                }
                report.scene_installs = self.scene_generation - initial_generation;
                return Ok(report);
            };
            let dx = target[0] - world[0];
            let dz = target[1] - world[2];
            let remaining = dx.hypot(dz);
            let tolerance = if distance < 50. { 2. } else { 10. };
            if remaining <= tolerance {
                report.waypoints_reached += 1;
                continue;
            }
            if let Some(delta) = session.rebase_streamed_origin_headless(&mut self.origin, world)? {
                vehicle.shift_origin(delta)?;
                report.origin_shifts += 1;
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let ready = self.poll(&[[world[0], world[2]]], &BTreeSet::new())?;
                self.ensure_vehicle_static_scene()?;
                if ready && self.install_pending(session)? {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("Timed out loading vehicle collision cells".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let diagnostics = self.preview.diagnostics();
            if max_cell_bytes.is_some_and(|limit| diagnostics.estimated_bytes > limit) {
                return Err("Vehicle traversal exceeded the cell memory budget".into());
            }
            report.peak_resident_cells = report.peak_resident_cells.max(diagnostics.resident_cells);
            report.peak_estimated_cell_bytes = report
                .peak_estimated_cell_bytes
                .max(diagnostics.estimated_bytes);
            if let Some(bundle) = hlod.as_deref_mut() {
                let generation = self.scene_generation;
                let origin = self.origin.position();
                if hlod_tree
                    .as_ref()
                    .is_none_or(|(_, g, o)| *g != generation || *o != origin)
                {
                    let (_, tree) = self.prepare_hlod(session, bundle)?;
                    hlod_tree = Some((tree, generation, origin));
                }
                if let Some((tree, _, _)) = &mut hlod_tree {
                    let selection = tree.select(vehicle.state().position)?;
                    if !selection.proxies.is_empty() {
                        report.hlod_selected_ticks += 1;
                        report.hlod_selected_rebased_ticks += u64::from(report.origin_shifts > 0);
                        report.peak_hlod_proxies =
                            report.peak_hlod_proxies.max(selection.proxies.len());
                    }
                }
            }
            let heading = (dx as f32).atan2(dz as f32);
            let error = (heading - state.yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            let desired = speed.min((remaining as f32 * 5.).sqrt())
                * (1. - 0.7 * (error.abs() / std::f32::consts::PI).min(1.));
            let input = VehicleInput {
                throttle: if state.speed < desired { 1. } else { 0. },
                brake: if state.speed > desired + 0.2 { 1. } else { 0. },
                steering: (error * 2.).clamp(-1., 1.),
            };
            vehicle.step(session, input, 1. / 60.)?;
            let next = vehicle.state();
            let next_world = self.origin.to_world(next.position)?;
            report.distance_travelled +=
                (next_world[0] - previous[0]).hypot(next_world[2] - previous[2]);
            report.peak_speed = report.peak_speed.max(next.speed.abs());
            report.grounded_ticks += u64::from(next.grounded);
            report.blocked_ticks += u64::from(next.blocked);
            report.ticks += 1;
            blocked_streak = if next.blocked { blocked_streak + 1 } else { 0 };
            if next_world[1] < -1000. || blocked_streak >= 120 {
                return Err(format!("Vehicle blocked or fell below safety floor at {next_world:?}, waypoint {}, speed {}", report.waypoints_reached, next.speed));
            }
            previous = next_world;
        }
        Err("Vehicle traversal exceeded its fixed tick budget".into())
    }

    fn ensure_vehicle_static_scene(&self) -> Result<(), String> {
        if self
            .preview
            .scene()
            .box_colliders
            .iter()
            .any(|c| c.body.is_some())
        {
            return Err("Vehicle verification requires a static collision scene".into());
        }
        Ok(())
    }

    fn verify_walk_inner(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        route: &[[f64; 2]],
        mut hlod: Option<&mut gana_runtime::WorldHlodBundle>,
        max_cell_bytes: Option<u64>,
    ) -> Result<WalkVerification, String> {
        let start = self.origin.to_world(session.character().position)?;
        let mut result = WalkVerification::default();
        let mut hlod_tree: Option<(gana_runtime::HlodTree, u64, [f64; 3])> = None;
        let initial_generation = self.scene_generation;
        let mut previous = start;
        let mut stalled = 0u32;
        let mut from = [start[0], start[2]];
        let mut distance = 0.;
        for &target in route {
            distance += (target[0] - from[0]).hypot(target[1] - from[1]);
            from = target;
        }
        // Allow twice the nominal walking time plus a bounded settling interval.
        let speed = f64::from(session.character().config.speed);
        if speed <= 0. {
            return Err("Traversal requires a positive character speed".into());
        }
        let limit = ((distance * 120. / speed).ceil() as u64).saturating_add(1200);
        if limit > 100_000_000 {
            return Err("Traversal exceeds the maximum fixed tick budget".into());
        }
        session.input().clear();
        session.set_view_yaw(0.)?;
        while result.ticks < limit {
            let position = self.origin.to_world(session.character().position)?;
            let Some(target) = route.get(result.waypoints_reached) else {
                result.scene_installs = self.scene_generation - initial_generation;
                if result.grounded_ticks == 0 {
                    return Err("Walk never made ground contact".into());
                }
                return Ok(result);
            };
            let dx = target[0] - position[0];
            let dz = target[1] - position[2];
            let remaining = dx.hypot(dz);
            if remaining <= 0.05 {
                result.waypoints_reached += 1;
                continue;
            }
            // Scale the final step to avoid overshooting at higher travel speeds.
            let input_scale =
                (remaining / (f64::from(session.character().config.speed) / 60.)).min(1.);
            // At zero view yaw, negative input axes move along positive world axes.
            session.input().set_stick(
                0,
                [
                    (-dx / remaining * input_scale) as f32,
                    (-dz / remaining * input_scale) as f32,
                ],
                0.,
            )?;
            if session
                .rebase_streamed_origin_headless(&mut self.origin, position)?
                .is_some()
            {
                result.origin_shifts += 1;
            }
            self.wait_for_session(session)?;
            let diagnostics = self.preview.diagnostics();
            if max_cell_bytes.is_some_and(|limit| diagnostics.estimated_bytes > limit) {
                return Err(format!(
                    "Traversal exceeded the estimated cell memory budget: {} bytes",
                    diagnostics.estimated_bytes
                ));
            }
            if let Some(bundle) = hlod
                .as_deref_mut()
                .filter(|_| session.graph_state().is_none())
            {
                let generation = self.scene_generation;
                let origin = self.origin.position();
                if hlod_tree
                    .as_ref()
                    .is_none_or(|(_, g, o)| *g != generation || *o != origin)
                {
                    let (_, tree) = self.prepare_hlod(session, bundle)?;
                    hlod_tree = Some((tree, generation, origin));
                }
                if let Some((tree, _, _)) = &mut hlod_tree {
                    let selection = tree.select(session.character().position)?;
                    if !selection.proxies.is_empty() {
                        result.hlod_selected_ticks += 1;
                        result.peak_hlod_proxies =
                            result.peak_hlod_proxies.max(selection.proxies.len());
                    }
                }
            }
            result.peak_resident_cells = result.peak_resident_cells.max(diagnostics.resident_cells);
            result.peak_estimated_cell_bytes = result
                .peak_estimated_cell_bytes
                .max(diagnostics.estimated_bytes);
            session.advance(1. / 60.)?;
            session.drain_graph_signals();
            session.drain_trigger_events();
            session.drain_cinematic_events();
            session.drain_audio_interactions();
            result.ticks += 1;
            result.grounded_ticks += u64::from(session.character().grounded);
            let next = self.origin.to_world(session.character().position)?;
            let moved = (next[0] - previous[0]).hypot(next[2] - previous[2]);
            result.distance_travelled += moved;
            result.peak_horizontal_speed = result.peak_horizontal_speed.max(moved * 60.);
            stalled = if moved < 0.0001 { stalled + 1 } else { 0 };
            if stalled >= 120 || next[1] < -1000. {
                return Err("Walk stalled or fell below the safety floor".into());
            }
            previous = next;
        }
        Err("Walk exceeded its fixed tick budget".into())
    }
    /// Coordinate the local simulation frame with the global streaming catalog.
    /// The caller must hold the audio worker lock while supplying audio state.
    pub fn rebase_at_character(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        particles: Option<&mut gana_runtime::SceneParticles>,
        audio: Option<&mut gana_runtime::SceneAudio>,
        listener: Option<&mut gana_runtime::ListenerMotion>,
    ) -> Result<Option<[f32; 3]>, String> {
        let observer = self.origin.to_world(session.character().position)?;
        session.rebase_streamed_origin_with_effects(
            &mut self.origin,
            observer,
            particles,
            audio,
            listener,
        )
    }

    pub fn origin(&self) -> gana_core::WorldOrigin {
        self.origin
    }

    /// Check the threshold without taking the audio worker lock.
    pub fn needs_rebase(&self, session: &gana_runtime::PlaySession) -> Result<bool, String> {
        let mut origin = self.origin;
        Ok(origin
            .rebase_exact(origin.to_world(session.character().position)?)?
            .is_some())
    }

    pub fn start(
        path: &Path,
    ) -> Result<(Self, crate::GamePackage, gana_runtime::PlaySession), String> {
        let preview = WorldPreview::open(path)?;
        if !preview.world.catalog().includes_collider_bounds() {
            return Err(
                "Re-export the world to include collider bounds before using streamed gameplay"
                    .into(),
            );
        }
        gana_runtime::PlaySession::validate_streamed_static_scene(preview.scene())?;
        let graph_objects = match &preview.scene().visual_graph {
            Some(text) => WorldBundle::load_graph_objects(
                path,
                preview.world.catalog(),
                &gana_runtime::Graph::decode(text)?,
            )?,
            None => Default::default(),
        };
        let mut game = Self {
            preview,
            origin: gana_core::WorldOrigin::new(1024., 2048.)?,
            pending_install: true,
            graph_objects,
            scene_generation: 0,
            body_owners: Default::default(),
        };
        let spawn = game
            .preview
            .scene()
            .player_start
            .map_or([0., 2., 0.], |s| s.position);
        game.wait_for_position([f64::from(spawn[0]), f64::from(spawn[2])])?;
        let package = crate::GamePackage {
            asset_root: path.to_owned(),
            scene: gana_runtime::localize_streamed_scene(game.preview.scene(), game.origin)?,
            hlod: Vec::new(),
            behaviors: None,
            virtual_textures: Default::default(),
        };
        gana_runtime::PlaySession::validate_streamed_static_scene(&package.scene)?;
        let ids = game.graph_objects.keys().copied().collect();
        let mut session = package.start_with_world_objects(Some(&ids))?;
        game.wait_for_session(&mut session)?;
        Ok((game, package, session))
    }

    fn poll(
        &mut self,
        observers: &[[f64; 2]],
        pinned: &BTreeSet<gana_core::CellCoord>,
    ) -> Result<bool, String> {
        self.preview.poll_residency_pinned(observers, pinned)?;
        let diagnostics = self.preview.diagnostics();
        // Distant candidates may be excluded by the streaming budget. Gameplay
        // only requires collision near each observer and explicitly pinned cells.
        if diagnostics.pending_loads != 0 {
            return Ok(false);
        }
        let mut required = BTreeSet::new();
        for &position in observers {
            required.extend(self.preview.missing_near(position)?);
        }
        required.extend(
            pinned
                .iter()
                .copied()
                .filter(|cell| !self.preview.world.cells().contains_key(cell)),
        );
        if !required.is_empty() {
            let excluded: Vec<_> = required
                .iter()
                .filter_map(|&cell| {
                    self.preview
                        .world
                        .cell_diagnostics(cell)
                        .and_then(|diagnostic| diagnostic.exclusion)
                        .map(|detail| (cell, detail))
                })
                .collect();
            if !excluded.is_empty() {
                return Err(format!(
                    "Required world cells exceed the residency budget: {excluded:?}"
                ));
            }
            let states: Vec<_> = required
                .iter()
                .map(|&cell| (cell, self.preview.world.cell_diagnostics(cell)))
                .collect();
            return Err(format!("Required world cells failed to load: {states:?}"));
        }
        if self.preview.dirty {
            for (&cell, scene) in self.preview.world.cells() {
                for object in &scene.objects {
                    if self
                        .graph_objects
                        .get(&object.id)
                        .is_some_and(|owner| *owner != cell)
                    {
                        return Err(format!(
                            "Graph object {} is in the wrong world cell",
                            object.id
                        ));
                    }
                }
            }
            for (&id, &owner) in &self.graph_objects {
                if let Some(scene) = self.preview.world.cells().get(&owner) {
                    if !scene.objects.iter().any(|object| object.id == id) {
                        return Err(format!(
                            "Graph object {id} is missing from its indexed cell"
                        ));
                    }
                }
            }
        }
        self.pending_install |= self.preview.refresh_snapshot()?;
        Ok(true)
    }

    fn wait_for_position(&mut self, position: [f64; 2]) -> Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if self.poll(&[position], &BTreeSet::new())? {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err("Timed out loading the streamed gameplay spawn".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn world_xz(&self, p: [f32; 3]) -> Result<[f64; 2], String> {
        let world = self.origin.to_world(p)?;
        Ok([world[0], world[2]])
    }

    fn observers(&self, session: &gana_runtime::PlaySession) -> Result<Vec<[f64; 2]>, String> {
        let p = session.character().position;
        let mut observers = vec![self.world_xz(p)?];
        let camera = session
            .cinematic_pose()?
            .map(|pose| pose.position)
            .or(session.scene_camera_pose()?.map(|pose| pose.position));
        if let Some(camera) = camera {
            observers.push(self.world_xz(camera)?);
        }
        Ok(observers)
    }

    /// Check for a camera cut or movement into an unloaded area after a tick.
    pub fn presentation_ready(&self, session: &gana_runtime::PlaySession) -> Result<bool, String> {
        for observer in self.observers(session)? {
            if !self.preview.missing_near(observer)?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Return false while loading. Call before each simulation advance.
    pub fn sync(&mut self, session: &mut gana_runtime::PlaySession) -> Result<bool, String> {
        let mut observers = self.observers(session)?;
        let size = self.preview.world.catalog().cell_size();
        let partition = gana_core::WorldPartition::new(size)?;
        for &(id, owner, index) in &self.body_owners {
            let object = session
                .scene()
                .objects
                .get(index)
                .filter(|o| o.id == id)
                .ok_or("Missing resident dynamic object")?;
            let p = object.transform.position;
            if partition.cell_at(self.world_xz(p)?)? != owner {
                session.register_streamed_body_migration(
                    id,
                    owner,
                    self.preview.world.catalog(),
                )?;
            }
        }
        let migrations = session.streamed_body_migrations()?;
        let mut pinned = BTreeSet::new();
        let mut active = BTreeSet::new();
        // Follow bodies reachable from the player, camera, or another active
        // body. The source retains authored components and constraints.
        loop {
            let mut changed = false;
            for migration in &migrations {
                if active.contains(&migration.id) {
                    continue;
                }
                let bounds = self
                    .preview
                    .world
                    .catalog()
                    .coverage(migration.source)
                    .ok_or("Missing migrating body source")?;
                let point = self.world_xz(migration.position)?;
                let near = observers.iter().any(|p| {
                    let dx = (bounds.min[0] - p[0]).max(0.).max(p[0] - bounds.max[0]);
                    let dz = (bounds.min[1] - p[1]).max(0.).max(p[1] - bounds.max[1]);
                    dx.hypot(dz) <= stream_config().unload_distance
                        || (point[0] - p[0]).hypot(point[1] - p[1])
                            <= stream_config().unload_distance
                });
                if !near {
                    continue;
                }
                active.insert(migration.id);
                pinned.insert(migration.source);
                if !observers.contains(&point) {
                    if observers.len() >= 64 {
                        return Err("Migrating bodies exceed the world observer budget".into());
                    }
                    observers.push(point);
                }
                changed = true;
            }
            if !changed {
                break;
            }
        }
        // Cover resident bodies before the next simulation batch, including
        // bodies still inside their source cell. The session runs at 60 Hz
        // with at most eight catch-up steps per advance.
        let margin = stream_config().load_distance * 0.5;
        let migration_sources = pinned.clone();
        for &(id, source, _) in &self.body_owners {
            let bounds = self
                .preview
                .world
                .catalog()
                .coverage(source)
                .ok_or("Missing body source")?;
            let source_near = observers.iter().any(|p| {
                let dx = (bounds.min[0] - p[0]).max(0.).max(p[0] - bounds.max[0]);
                let dz = (bounds.min[1] - p[1]).max(0.).max(p[1] - bounds.max[1]);
                dx.hypot(dz) <= stream_config().unload_distance
                    || migration_sources.contains(&source)
            });
            if !source_near {
                continue;
            }
            let body = session
                .box_state(id)
                .ok_or("Missing resident streamed body")?;
            let travel = f64::from(body.velocity[0].hypot(body.velocity[2])) * (8. / 60.);
            let radius = f64::from(body.half_extents[0].hypot(body.half_extents[2]));
            if travel + radius > margin {
                return Err(format!(
                    "Streamed body {id} exceeds the collision lookahead budget"
                ));
            }
            let point = self.world_xz(body.position)?;
            // Prioritize every cell intersecting the conservative swept footprint.
            pinned.extend(self.preview.world.catalog().near(point, travel + radius)?);
            if !observers
                .iter()
                .any(|p| (point[0] - p[0]).hypot(point[1] - p[1]) <= margin)
            {
                if observers.len() >= 64 {
                    return Err("Moving bodies exceed the world observer budget".into());
                }
                observers.push(point);
            }
        }
        if !self.poll(&observers, &pinned)? {
            return Ok(false);
        }
        for migration in migrations.iter().filter(|m| active.contains(&m.id)) {
            let cell = self
                .preview
                .world
                .cells()
                .get(&migration.source)
                .ok_or("Missing pinned body source")?;
            if !cell
                .box_colliders
                .iter()
                .any(|c| c.object == migration.id && c.body.is_some())
            {
                return Err(format!(
                    "Migrating body {} is missing from its authored cell",
                    migration.id
                ));
            }
        }
        self.install_pending(session)
    }

    fn install_pending(&mut self, session: &mut gana_runtime::PlaySession) -> Result<bool, String> {
        if self.pending_install {
            let indices: std::collections::HashMap<_, _> = self
                .preview
                .scene()
                .objects
                .iter()
                .enumerate()
                .map(|(index, object)| (object.id, index))
                .collect();
            let mut owners = Vec::new();
            for (&owner, cell) in self.preview.world.cells() {
                for collider in cell.box_colliders.iter().filter(|c| c.body.is_some()) {
                    owners.push((
                        collider.object,
                        owner,
                        *indices
                            .get(&collider.object)
                            .ok_or("Missing streamed dynamic object")?,
                    ));
                }
            }
            let local = gana_runtime::localize_streamed_scene(self.preview.scene(), self.origin)?;
            session.replace_streamed_static_scene(&local)?;
            self.body_owners = owners;
            self.pending_install = false;
            self.scene_generation = self.scene_generation.wrapping_add(1);
            // Validate newly restored bodies and their collision coverage
            // before allowing the next simulation advance.
            return Ok(false);
        }
        Ok(true)
    }

    /// Changes whenever a new resident scene is installed.
    pub fn scene_generation(&self) -> u64 {
        self.scene_generation
    }

    /// World-coordinate catalog and residency used to select probe capture cells.
    pub fn reflection_probe_world(&self) -> &WorldPreview {
        &self.preview
    }

    /// Wait until resident collision and presentation reflect pending world changes.
    pub fn wait_for_session(
        &mut self,
        session: &mut gana_runtime::PlaySession,
    ) -> Result<(), String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !self.sync(session)? {
            if std::time::Instant::now() >= deadline {
                return Err("Timed out loading streamed gameplay cells".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Ok(())
    }

    /// Advance a fixed number of headless ticks, waiting for required cells.
    pub fn advance_ticks(
        &mut self,
        session: &mut gana_runtime::PlaySession,
        ticks: u32,
    ) -> Result<(), String> {
        for _ in 0..ticks {
            self.wait_for_session(session)?;
            session.advance(1. / 60.)?;
            session.drain_graph_signals();
            session.drain_trigger_events();
            session.drain_cinematic_events();
            session.drain_audio_interactions();
        }
        Ok(())
    }
}
