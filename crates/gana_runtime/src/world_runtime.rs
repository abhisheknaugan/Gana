use crate::{
    LoadOutcome, StreamAction, StreamConfig, WorldBundle, WorldCellStore, WorldLoader,
    WorldStreamer,
};
use gana_core::{CellCoord, Scene, WorldCellCatalog};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type TerrainCacheStatsHandle = Arc<Mutex<crate::WorldTerrainCacheStats>>;
type MeshCacheStatsHandle = Arc<Mutex<crate::WorldMeshCacheStats>>;
type WorldCellLoader = WorldLoader<(Scene, u64)>;
type LoaderWithCacheStats = (
    WorldCellLoader,
    Option<TerrainCacheStatsHandle>,
    Option<MeshCacheStatsHandle>,
);

#[path = "world_change_apply.rs"]
mod change_apply;

fn check_shared_resources<'a, T: PartialEq + 'a>(
    incoming: &'a [T],
    existing: impl Iterator<Item = &'a T>,
    key: impl Fn(&T) -> u64,
    error: &str,
) -> Result<(), String> {
    if incoming.is_empty() {
        return Ok(());
    }
    let incoming: HashMap<_, _> = incoming.iter().map(|value| (key(value), value)).collect();
    for value in existing {
        if incoming
            .get(&key(value))
            .is_some_and(|other| *other != value)
        {
            return Err(error.into());
        }
    }
    Ok(())
}

/// Check shared identities before installation, without cloning resident scenes.
fn validate_shared_resources(
    scene: &Scene,
    cells: &BTreeMap<CellCoord, Scene>,
) -> Result<(), String> {
    check_shared_resources(
        &scene.assets,
        cells.values().flat_map(|cell| &cell.assets),
        |asset| asset.id,
        "Conflicting world mesh assets",
    )?;
    check_shared_resources(
        &scene.asset_sources,
        cells.values().flat_map(|cell| &cell.asset_sources),
        |source| source.mesh,
        "Conflicting world asset sources",
    )?;
    check_shared_resources(
        &scene.lod_chains,
        cells.values().flat_map(|cell| &cell.lod_chains),
        |chain| chain.base,
        "Conflicting world LOD chains",
    )?;
    check_shared_resources(
        &scene.terrains,
        cells.values().flat_map(|cell| &cell.terrains),
        |terrain| terrain.mesh,
        "Conflicting world terrain assets",
    )?;
    check_shared_resources(
        &scene.audio_clips,
        cells.values().flat_map(|cell| &cell.audio_clips),
        |clip| clip.id,
        "Conflicting world audio clips",
    )
}

fn finish_cell_load(
    result: Result<(Scene, u64), String>,
    catalog: &WorldCellCatalog,
    changes: Option<&crate::WorldChanges>,
    request: crate::StreamRequest,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Scene, u64), String> {
    let (mut scene, size) = result?;
    if cancelled() {
        return Err("World cell load cancelled".into());
    }
    let coverage = catalog.coverage(request.cell).ok_or("Unknown world cell")?;
    if let Some(bounds) =
        gana_core::WorldSceneCells::coverage_in_cell(&scene, catalog.cell_size(), request.cell)?
    {
        if (0..2).any(|i| bounds.min[i] < coverage.min[i] || bounds.max[i] > coverage.max[i]) {
            return Err("World cell exceeds catalog coverage".into());
        }
    }
    if cancelled() {
        return Err("World cell load cancelled".into());
    }
    if let Some(changes) = changes {
        changes.apply_to_cell(catalog, request.cell, &mut scene)?;
    }
    Ok((scene, size))
}

#[derive(Debug, Default)]
pub struct WorldUpdate {
    pub loaded: Vec<CellCoord>,
    pub unloaded: Vec<CellCoord>,
    pub failed: Vec<(CellCoord, String)>,
    /// Loads postponed while the worker still owns all request slots.
    pub deferred_loads: Vec<CellCoord>,
    /// Decoded cells that could not be installed within the current budgets.
    pub budget_rejected: Vec<CellCoord>,
    /// Time from submission through installation for each loaded cell.
    pub load_latencies: Vec<(CellCoord, Duration)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldDiagnostics {
    pub resident_cells: usize,
    pub pending_loads: usize,
    pub excluded_cells: usize,
    pub failed_cells: usize,
    pub serialized_bytes: u64,
    pub estimated_bytes: u64,
}

/// Budget availability at the point a candidate cell was excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldBudgetExclusion {
    pub serialized_required: Option<u64>,
    pub serialized_available: Option<u64>,
    pub estimated_required: Option<u64>,
    pub estimated_available: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldCellState {
    Unloaded,
    Loading,
    Resident,
    Unloading,
    BudgetExcluded,
    Failed,
}

/// Snapshot of the last known state. Sizes may be unknown until a cell loads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldCellDiagnostics {
    pub state: WorldCellState,
    pub ticket: Option<u64>,
    pub serialized_bytes: Option<u64>,
    pub estimated_bytes: Option<u64>,
    pub exclusion: Option<WorldBudgetExclusion>,
    pub error: Option<String>,
}

/// Optional independent limits for streamed worlds. None leaves a limit unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldStreamOptions {
    pub serialized_cell_bytes: Option<u64>,
    pub estimated_cell_bytes: Option<u64>,
    pub terrain_cache_bytes: Option<u64>,
}

/// Owns the active cell scenes and installs only results with current stream tickets.
pub struct StreamedWorld {
    global: Scene,
    catalog: WorldCellCatalog,
    streamer: WorldStreamer,
    loader: WorldLoader<(Scene, u64)>,
    store: WorldCellStore,
    config: StreamConfig,
    byte_budget: Option<u64>,
    memory_budget: Option<u64>,
    terrain_cache_budget: Option<Arc<AtomicU64>>,
    terrain_field_budget: Option<Arc<AtomicU64>>,
    terrain_cache_stats: Option<TerrainCacheStatsHandle>,
    mesh_cache_stats: Option<MeshCacheStatsHandle>,
    mesh_cache_budget: Option<crate::WorldMeshCacheBudget>,
    file_sizes: BTreeMap<CellCoord, u64>,
    memory_sizes: BTreeMap<CellCoord, u64>,
    resident_sizes: crate::world_residency::CellByteLedger,
    resident_memory: crate::world_residency::CellByteLedger,
    budget_excluded: BTreeSet<CellCoord>,
    budget_details: BTreeMap<CellCoord, WorldBudgetExclusion>,
    cells: BTreeMap<CellCoord, Scene>,
    owners: HashMap<u64, CellCoord>,
    failed: BTreeMap<CellCoord, String>,
    submitted: HashMap<u64, Instant>,
    metrics: crate::world_stream_metrics::StreamMetrics,
    changes: Option<Arc<crate::WorldChanges>>,
    changes_generation: u64,
}

impl StreamedWorld {
    /// Enable verified mesh reuse alongside the existing cell and terrain budgets.
    pub fn with_asset_caches(
        bundle: WorldBundle,
        config: StreamConfig,
        options: WorldStreamOptions,
        changes: Option<crate::WorldChanges>,
        mesh_budget: crate::WorldMeshCacheBudget,
    ) -> Result<Self, String> {
        if [
            options.serialized_cell_bytes,
            options.estimated_cell_bytes,
            options.terrain_cache_bytes,
        ]
        .contains(&Some(0))
        {
            return Err("World budgets must be positive".into());
        }
        crate::WorldMeshCache::new(mesh_budget)?;
        Self::with_caches(
            bundle,
            config,
            options.serialized_cell_bytes,
            options.estimated_cell_bytes,
            changes,
            options.terrain_cache_bytes,
            Some(mesh_budget),
        )
    }

    /// Combine cell budgets, terrain caching and persistent changes.
    pub fn with_options(
        bundle: WorldBundle,
        config: StreamConfig,
        options: WorldStreamOptions,
        changes: Option<crate::WorldChanges>,
    ) -> Result<Self, String> {
        if [
            options.serialized_cell_bytes,
            options.estimated_cell_bytes,
            options.terrain_cache_bytes,
        ]
        .contains(&Some(0))
        {
            return Err("World budgets must be positive".into());
        }
        Self::with_budget(
            bundle,
            config,
            options.serialized_cell_bytes,
            options.estimated_cell_bytes,
            changes,
            options.terrain_cache_bytes,
        )
    }

    pub fn new(bundle: WorldBundle, config: StreamConfig) -> Result<Self, String> {
        Self::with_budget(bundle, config, None, None, None, None)
    }

    /// Limit resident serialized cell bytes. Decoded scene and GPU memory are separate.
    pub fn with_byte_budget(
        bundle: WorldBundle,
        config: StreamConfig,
        max_bytes: u64,
    ) -> Result<Self, String> {
        if max_bytes == 0 {
            return Err("World byte budget must be positive".into());
        }
        Self::with_budget(bundle, config, Some(max_bytes), None, None, None)
    }

    /// Limit estimated decoded cell heap bytes. Global, GPU and transient IO memory are excluded.
    pub fn with_memory_budget(
        bundle: WorldBundle,
        config: StreamConfig,
        max_bytes: u64,
    ) -> Result<Self, String> {
        if max_bytes == 0 {
            return Err("World memory budget must be positive".into());
        }
        Self::with_budget(bundle, config, None, Some(max_bytes), None, None)
    }

    /// Stream cells with a fixed set of validated persistent transform overrides.
    pub fn with_changes(
        bundle: WorldBundle,
        config: StreamConfig,
        changes: crate::WorldChanges,
    ) -> Result<Self, String> {
        Self::with_budget(bundle, config, None, None, Some(changes), None)
    }

    /// Combine persistent overrides with serialized and decoded memory limits.
    pub fn with_changes_and_budgets(
        bundle: WorldBundle,
        config: StreamConfig,
        changes: crate::WorldChanges,
        byte_budget: Option<u64>,
        memory_budget: Option<u64>,
    ) -> Result<Self, String> {
        if byte_budget == Some(0) || memory_budget == Some(0) {
            return Err("World budgets must be positive".into());
        }
        Self::with_budget(
            bundle,
            config,
            byte_budget,
            memory_budget,
            Some(changes),
            None,
        )
    }

    /// Retain verified terrain between cell loads within a serialized-byte budget.
    /// This cache is separate from the resident cell and decoded-memory budgets.
    pub fn with_terrain_cache(
        bundle: WorldBundle,
        config: StreamConfig,
        terrain_bytes: u64,
    ) -> Result<Self, String> {
        if terrain_bytes == 0 {
            return Err("World terrain cache budget must be positive".into());
        }
        Self::with_budget(bundle, config, None, None, None, Some(terrain_bytes))
    }

    fn with_budget(
        bundle: WorldBundle,
        config: StreamConfig,
        byte_budget: Option<u64>,
        memory_budget: Option<u64>,
        changes: Option<crate::WorldChanges>,
        terrain_cache: Option<u64>,
    ) -> Result<Self, String> {
        Self::with_caches(
            bundle,
            config,
            byte_budget,
            memory_budget,
            changes,
            terrain_cache,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_caches(
        bundle: WorldBundle,
        config: StreamConfig,
        byte_budget: Option<u64>,
        memory_budget: Option<u64>,
        changes: Option<crate::WorldChanges>,
        terrain_cache: Option<u64>,
        mesh_budget: Option<crate::WorldMeshCacheBudget>,
    ) -> Result<Self, String> {
        if let Some(changes) = &changes {
            changes.validate_catalog(&bundle.catalog)?;
        }
        let streamer = WorldStreamer::for_catalog(&bundle.catalog, config)?;
        let store = bundle.store;
        let changes = changes.map(Arc::new);
        let terrain_cache = terrain_cache.map(|budget| Arc::new(AtomicU64::new(budget)));
        // Zero represents an unlimited decoded-field budget.
        let terrain_field_budget = terrain_cache.as_ref().map(|_| Arc::new(AtomicU64::new(0)));
        let (loader, terrain_cache_stats, mesh_cache_stats) = Self::make_loader(
            &store,
            &bundle.catalog,
            changes.clone(),
            config.max_in_flight,
            terrain_cache.clone(),
            terrain_field_budget.clone(),
            mesh_budget,
        )?;
        Ok(Self {
            global: bundle.global,
            catalog: bundle.catalog,
            streamer,
            loader,
            store,
            config,
            byte_budget,
            memory_budget,
            terrain_cache_budget: terrain_cache,
            terrain_field_budget,
            terrain_cache_stats,
            mesh_cache_stats,
            mesh_cache_budget: mesh_budget,
            file_sizes: BTreeMap::new(),
            memory_sizes: BTreeMap::new(),
            resident_sizes: Default::default(),
            resident_memory: Default::default(),
            budget_excluded: BTreeSet::new(),
            budget_details: BTreeMap::new(),
            cells: BTreeMap::new(),
            owners: HashMap::new(),
            failed: BTreeMap::new(),
            submitted: HashMap::new(),
            metrics: Default::default(),
            changes,
            changes_generation: 0,
        })
    }

    fn make_loader(
        store: &WorldCellStore,
        catalog: &WorldCellCatalog,
        changes: Option<Arc<crate::WorldChanges>>,
        capacity: usize,
        terrain_budget: Option<Arc<AtomicU64>>,
        field_budget: Option<Arc<AtomicU64>>,
        mesh_budget: Option<crate::WorldMeshCacheBudget>,
    ) -> Result<LoaderWithCacheStats, String> {
        let store = store.clone();
        let catalog = catalog.clone();
        let mut applied_budget = terrain_budget
            .as_ref()
            .map(|budget| budget.load(Ordering::Acquire));
        let mut terrain_cache = applied_budget
            .map(crate::WorldTerrainCache::new)
            .transpose()?;
        let mut applied_field_budget = field_budget
            .as_ref()
            .map_or(0, |budget| budget.load(Ordering::Acquire));
        if let Some(cache) = &mut terrain_cache {
            cache.set_field_budget((applied_field_budget != 0).then_some(applied_field_budget))?;
        }
        let stats = terrain_cache
            .as_ref()
            .map(|cache| Arc::new(Mutex::new(cache.stats())));
        let worker_stats = stats.clone();
        let mut mesh_cache = mesh_budget.map(crate::WorldMeshCache::new).transpose()?;
        let mesh_stats = mesh_cache
            .as_ref()
            .map(|cache| Arc::new(Mutex::new(cache.stats())));
        let worker_mesh_stats = mesh_stats.clone();
        let loader = WorldLoader::new_cancellable(capacity, move |request, cancelled| {
            let result = if let Some(cache) = &mut terrain_cache {
                if let Some(budget) = &terrain_budget {
                    let requested = budget.load(Ordering::Acquire);
                    if Some(requested) != applied_budget {
                        cache.set_budget(requested)?;
                        applied_budget = Some(requested);
                    }
                }
                if let Some(budget) = &field_budget {
                    let requested = budget.load(Ordering::Acquire);
                    if requested != applied_field_budget {
                        cache.set_field_budget((requested != 0).then_some(requested))?;
                        applied_field_budget = requested;
                    }
                }
                let result = cache.load_with_mesh_cache(
                    &store,
                    request.cell,
                    cancelled,
                    mesh_cache.as_mut(),
                );
                if let Some(stats) = &worker_stats {
                    if let Ok(mut snapshot) = stats.lock() {
                        *snapshot = cache.stats();
                    }
                }
                result
            } else if let Some(cache) = mesh_cache.as_mut() {
                cache.load_cell(&store, request.cell, cancelled)
            } else {
                store.load_with_size_cancellable(request.cell, cancelled)
            };
            if let (Some(cache), Some(stats)) = (&mesh_cache, &worker_mesh_stats) {
                if let Ok(mut snapshot) = stats.lock() {
                    *snapshot = cache.stats();
                }
            }
            finish_cell_load(result, &catalog, changes.as_deref(), request, cancelled)
        })?;
        Ok((loader, stats, mesh_stats))
    }

    /// Configure concurrent cell IO and decoding. Cache-enabled worlds retain
    /// their shared single-worker caches. Outstanding work must be drained first.
    pub fn set_load_workers(&mut self, workers: usize) -> Result<(), String> {
        if workers == 0 || workers > self.config.max_in_flight {
            return Err("Invalid world load worker count".into());
        }
        if self.terrain_cache_budget.is_some() || self.mesh_cache_budget.is_some() {
            return Err("Parallel loading requires world caches to be disabled".into());
        }
        if self.loader.pending_count() != 0 || !self.submitted.is_empty() {
            return Err("World loads must finish before changing worker count".into());
        }
        let store = self.store.clone();
        let catalog = Arc::new(self.catalog.clone());
        let changes = self.changes.clone();
        let loader = WorldLoader::with_worker_factory(self.config.max_in_flight, workers, |_| {
            let store = store.clone();
            let catalog = catalog.clone();
            let changes = changes.clone();
            move |request: crate::StreamRequest, cancelled: &dyn Fn() -> bool| {
                let result = store.load_with_size_cancellable(request.cell, cancelled);
                finish_cell_load(result, &catalog, changes.as_deref(), request, cancelled)
            }
        })?;
        self.loader = loader;
        Ok(())
    }

    /// Latest verified mesh cache counters, when enabled.
    pub fn mesh_cache_stats(&self) -> Option<crate::WorldMeshCacheStats> {
        self.mesh_cache_stats
            .as_ref()?
            .lock()
            .ok()
            .map(|stats| *stats)
    }

    /// Latest worker cache counters, when terrain caching is enabled.
    /// Replacing persistent changes starts a new worker and resets the counters.
    pub fn terrain_cache_stats(&self) -> Option<crate::WorldTerrainCacheStats> {
        self.terrain_cache_stats
            .as_ref()?
            .lock()
            .ok()
            .map(|stats| *stats)
    }

    /// Request a new terrain cache budget. The worker applies it before its
    /// next cell load. Existing resident scenes remain unchanged.
    pub fn set_terrain_cache_budget(&self, bytes: u64) -> Result<(), String> {
        if bytes == 0 {
            return Err("World terrain cache budget must be positive".into());
        }
        let budget = self
            .terrain_cache_budget
            .as_ref()
            .ok_or("World terrain cache is disabled")?;
        budget.store(bytes, Ordering::Release);
        Ok(())
    }

    /// Request an estimated decoded-field cache limit before the next load.
    /// `None` removes the limit. The serialized cache limit remains in force.
    pub fn set_terrain_field_budget(&self, bytes: Option<u64>) -> Result<(), String> {
        if bytes == Some(0) {
            return Err("World terrain field budget must be positive".into());
        }
        let budget = self
            .terrain_field_budget
            .as_ref()
            .ok_or("World terrain cache is disabled")?;
        budget.store(bytes.unwrap_or(0), Ordering::Release);
        Ok(())
    }

    pub fn catalog(&self) -> &gana_core::WorldCellCatalog {
        &self.catalog
    }

    /// A read-only handle for background access to nonresident source cells.
    pub fn cell_store(&self) -> WorldCellStore {
        self.store.clone()
    }

    /// Changes whenever persistent overrides are replaced.
    pub fn changes_generation(&self) -> u64 {
        self.changes_generation
    }

    pub fn global(&self) -> &Scene {
        &self.global
    }
    pub fn cells(&self) -> &BTreeMap<CellCoord, Scene> {
        &self.cells
    }

    pub fn resident_serialized_bytes(&self) -> u64 {
        self.resident_sizes.total()
    }

    pub fn resident_estimated_bytes(&self) -> u64 {
        self.resident_memory.total()
    }

    pub fn diagnostics(&self) -> WorldDiagnostics {
        WorldDiagnostics {
            resident_cells: self.cells.len(),
            pending_loads: self.loader.pending_count(),
            excluded_cells: self.budget_excluded.len(),
            failed_cells: self.failed.len(),
            serialized_bytes: self.resident_serialized_bytes(),
            estimated_bytes: self.resident_estimated_bytes(),
        }
    }

    /// Inspect one catalog cell without reading files or changing streaming state.
    /// Exclusion details describe the most recent budget selection.
    pub fn cell_diagnostics(&self, cell: CellCoord) -> Option<WorldCellDiagnostics> {
        self.catalog.coverage(cell)?;
        let request = self.streamer.pending_request(cell);
        let error = self.failed.get(&cell).cloned();
        let exclusion = self.budget_details.get(&cell).copied();
        let state = match request.map(|r| r.action) {
            Some(StreamAction::Load) => WorldCellState::Loading,
            Some(StreamAction::Unload) => WorldCellState::Unloading,
            None if self.cells.contains_key(&cell) => WorldCellState::Resident,
            None if error.is_some() => WorldCellState::Failed,
            None if exclusion.is_some() => WorldCellState::BudgetExcluded,
            None => WorldCellState::Unloaded,
        };
        Some(WorldCellDiagnostics {
            state,
            ticket: request.map(|r| r.ticket),
            serialized_bytes: self
                .resident_sizes
                .get(&cell)
                .or_else(|| self.file_sizes.get(&cell))
                .copied(),
            estimated_bytes: self
                .resident_memory
                .get(&cell)
                .or_else(|| self.memory_sizes.get(&cell))
                .copied(),
            exclusion,
            error,
        })
    }

    /// Cumulative streaming counts and latency percentiles over the latest 256 loads.
    pub fn stream_metrics(&self) -> crate::WorldStreamMetrics {
        self.metrics.snapshot()
    }

    pub fn budget_excluded(&self) -> &BTreeSet<CellCoord> {
        &self.budget_excluded
    }

    /// Details for exclusions in the most recent successful update.
    pub fn budget_exclusion_details(&self) -> &BTreeMap<CellCoord, WorldBudgetExclusion> {
        &self.budget_details
    }

    /// Change budgets for subsequent updates. Existing cells are reconsidered
    /// on the next update, so usage can temporarily exceed a reduced limit.
    pub fn set_budgets(
        &mut self,
        serialized: Option<u64>,
        estimated: Option<u64>,
    ) -> Result<(), String> {
        if serialized == Some(0) || estimated == Some(0) {
            return Err("World budgets must be positive".into());
        }
        self.byte_budget = serialized;
        self.memory_budget = estimated;
        self.budget_excluded.clear();
        self.budget_details.clear();
        Ok(())
    }

    /// Apply a system-memory sample to the decoded cell budget. The next
    /// streaming update reconsiders residency. Other budgets remain unchanged.
    pub fn apply_memory_pressure(
        &mut self,
        governor: &mut crate::WorldMemoryGovernor,
        available_bytes: u64,
    ) -> crate::WorldMemoryDecision {
        let decision = governor.sample(self.resident_estimated_bytes(), available_bytes);
        if self.memory_budget != Some(decision.budget_bytes) {
            self.memory_budget = Some(decision.budget_bytes);
            self.budget_excluded.clear();
            self.budget_details.clear();
        }
        decision
    }

    /// Assemble a scene for consumers that need a single snapshot, such as the editor preview.
    pub fn snapshot(&self) -> Result<Scene, String> {
        gana_core::WorldSceneCells::combine(&self.global, self.cells.values())
    }

    /// Retry cells whose files failed to load after the caller repairs them.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
        self.file_sizes.clear();
        self.memory_sizes.clear();
    }

    /// Persistent load or validation errors, retained until retried.
    pub fn failed_cells(&self) -> &BTreeMap<CellCoord, String> {
        &self.failed
    }

    /// Retry one repaired cell and invalidate its cached size estimates.
    pub fn retry_failed_cell(&mut self, cell: CellCoord) -> bool {
        if self.failed.remove(&cell).is_none() {
            return false;
        }
        self.file_sizes.remove(&cell);
        self.memory_sizes.remove(&cell);
        true
    }

    /// Forget cached size and failure information after an external cell edit.
    /// The caller must keep the world catalog valid for the replacement file.
    /// Resident or loading cells cannot be refreshed through this method.
    pub fn refresh_unloaded_cell(&mut self, cell: CellCoord) -> Result<(), String> {
        if self.catalog.coverage(cell).is_none() {
            return Err("Unknown world cell".into());
        }
        if self.streamer.retains(cell) {
            return Err("Cannot refresh a resident or loading world cell".into());
        }
        self.file_sizes.remove(&cell);
        self.memory_sizes.remove(&cell);
        self.failed.remove(&cell);
        self.budget_excluded.remove(&cell);
        self.budget_details.remove(&cell);
        Ok(())
    }

    fn select_budget(
        &mut self,
        observers: &crate::world_stream::StreamInterest,
        nearby: &BTreeSet<CellCoord>,
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<(), String> {
        if self.byte_budget.is_none() && self.memory_budget.is_none() {
            self.budget_excluded.clear();
            self.budget_details.clear();
            return Ok(());
        }
        let mut candidates = Vec::new();
        // Publish diagnostics only after the entire selection succeeds.
        let mut excluded = BTreeSet::new();
        let mut details = BTreeMap::new();
        for &cell in nearby.union(pinned) {
            let Some(bounds) = self.catalog.coverage(cell) else {
                continue;
            };
            let limit = if self.streamer.retains(cell) {
                self.config.unload_distance
            } else {
                self.config.load_distance
            };
            let rank = observers.rank(bounds, limit).or_else(|| {
                pinned
                    .contains(&cell)
                    .then(|| (0, observers.current_distance(bounds)))
            });
            if let Some((tier, distance)) = rank.filter(|_| !self.failed.contains_key(&cell)) {
                candidates.push((tier, distance, cell));
            }
        }
        candidates.sort_by(|a, b| {
            pinned
                .contains(&b.2)
                .cmp(&pinned.contains(&a.2))
                .then(a.0.cmp(&b.0))
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        let mut available = self.byte_budget.unwrap_or(u64::MAX);
        let mut memory_available = self.memory_budget.unwrap_or(u64::MAX);
        let mut selected = 0usize;
        for (_, _, cell) in candidates {
            if selected == self.config.max_resident {
                break;
            }
            let size = self.byte_budget.and_then(|_| {
                self.resident_sizes.get(&cell).copied().or_else(|| {
                    self.file_sizes.get(&cell).copied().or_else(|| {
                        let size = self.store.serialized_size(cell).ok()?;
                        self.file_sizes.insert(cell, size);
                        Some(size)
                    })
                })
            });
            let memory = self
                .resident_memory
                .get(&cell)
                .or_else(|| self.memory_sizes.get(&cell))
                .copied();
            // Let the loader report missing or invalid files.
            if size.is_some_and(|size| size > available)
                || memory.is_some_and(|memory| memory > memory_available)
            {
                if pinned.contains(&cell) {
                    return Err(format!(
                        "Pinned world cell ({}, {}) exceeds the streaming budget",
                        cell.x, cell.z
                    ));
                }
                excluded.insert(cell);
                details.insert(
                    cell,
                    WorldBudgetExclusion {
                        serialized_required: size,
                        serialized_available: self.byte_budget.map(|_| available),
                        estimated_required: memory,
                        estimated_available: self.memory_budget.map(|_| memory_available),
                    },
                );
            } else {
                selected += 1;
                available = available.saturating_sub(size.unwrap_or(0));
                memory_available = memory_available.saturating_sub(memory.unwrap_or(0));
            }
        }
        self.budget_excluded = excluded;
        self.budget_details = details;
        Ok(())
    }

    /// Call from the owning thread. File IO runs on the loader thread.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<WorldUpdate, String> {
        self.update_observers(&[observer])
    }

    /// Update from local observer positions using the frame in which they were
    /// measured. Rebasing the frame does not change cell IDs or pending tickets.
    pub fn update_local_observers(
        &mut self,
        origin: &gana_core::WorldOrigin,
        observers: &[[f32; 3]],
    ) -> Result<WorldUpdate, String> {
        let world = crate::world_stream::world_observers(origin, observers)?;
        self.update_observers(&world)
    }

    /// Conservative local XZ content bounds for a catalog cell, including
    /// overhangs. Unknown cells return None.
    pub fn local_cell_bounds(
        &self,
        cell: CellCoord,
        origin: &gana_core::WorldOrigin,
    ) -> Result<Option<[[f32; 2]; 2]>, String> {
        self.catalog
            .coverage(cell)
            .map(|bounds| origin.local_xz_bounds(bounds))
            .transpose()
    }

    /// Stream one shared world around multiple observers within the same budgets.
    pub fn update_observers(&mut self, observers: &[[f64; 2]]) -> Result<WorldUpdate, String> {
        self.update_observers_pinned(observers, &BTreeSet::new())
    }

    /// Stream around observers while retaining explicitly required catalog cells.
    /// Pins share the normal cell and memory budgets and take priority over distance.
    pub fn update_observers_pinned(
        &mut self,
        observers: &[[f64; 2]],
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<WorldUpdate, String> {
        let interest = crate::world_stream::StreamInterest::current(observers)?;
        self.update_interest(&interest, pinned)
    }

    /// Prefetch along motion paths. Current demand and explicit pins take priority
    /// over forecast cells. Samples are expressed in the same world frame.
    pub fn update_predicted(
        &mut self,
        motions: &[crate::WorldObserverMotion],
        prediction: crate::WorldPrediction,
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<WorldUpdate, String> {
        let interest = crate::world_stream::StreamInterest::predicted(motions, prediction)?;
        self.update_interest(&interest, pinned)
    }

    fn update_interest(
        &mut self,
        observers: &crate::world_stream::StreamInterest,
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<WorldUpdate, String> {
        if pinned.len() > self.config.max_resident
            || pinned.iter().any(|cell| {
                self.catalog.coverage(*cell).is_none() || self.failed.contains_key(cell)
            })
        {
            return Err("Invalid or unavailable pinned world cells".into());
        }
        let nearby = observers.nearby(&self.catalog, self.config.unload_distance)?;
        self.select_budget(observers, &nearby, pinned)?;
        let excluded = self
            .failed
            .keys()
            .chain(&self.budget_excluded)
            .copied()
            .collect();
        let plan = self.streamer.plan_catalog_indexed(
            &self.catalog,
            observers,
            &nearby,
            pinned,
            &excluded,
        )?;
        let mut update = WorldUpdate::default();
        let mut submitted_count = 0;
        let mut cancelled_count = 0;
        for request in plan.cancelled {
            if request.action == StreamAction::Load {
                self.loader.cancel(request.ticket);
                self.submitted.remove(&request.ticket);
                cancelled_count += 1;
            }
        }
        while let Some(result) = self.loader.poll() {
            self.metrics.record_worker(result.timing);
            let request = result.request;
            let submitted = self.submitted.remove(&request.ticket);
            match result.outcome {
                LoadOutcome::Loaded((scene, bytes)) => {
                    self.file_sizes.insert(request.cell, bytes);
                    let memory = scene.estimated_heap_bytes();
                    self.memory_sizes.insert(request.cell, memory);
                    if self.byte_budget.is_some_and(|limit| {
                        bytes > limit.saturating_sub(self.resident_serialized_bytes())
                    }) || self.memory_budget.is_some_and(|limit| {
                        memory > limit.saturating_sub(self.resident_estimated_bytes())
                    }) {
                        if self.streamer.complete(request, false) {
                            update.budget_rejected.push(request.cell);
                        }
                        continue;
                    }
                    let valid = !scene.continuous_box_collisions
                        && scene.point_lights.is_empty()
                        && scene.spot_lights.is_empty()
                        && scene.localization_catalog.is_none()
                        && scene.cinematic_timeline.is_none()
                        && scene.scene_camera.is_none()
                        && scene.reflection_probe.is_none()
                        && scene.visual_graph.is_none()
                        && scene.visual_ui.is_none()
                        && scene
                            .objects
                            .iter()
                            .all(|o| !self.owners.contains_key(&o.id));
                    if !valid {
                        if self.streamer.complete(request, false) {
                            let error =
                                "Cell contains global data or duplicate object IDs".to_string();
                            self.failed.insert(request.cell, error.clone());
                            update.failed.push((request.cell, error));
                        }
                        continue;
                    }
                    if let Err(error) = validate_shared_resources(&scene, &self.cells) {
                        if self.streamer.complete(request, false) {
                            self.failed.insert(request.cell, error.clone());
                            update.failed.push((request.cell, error));
                        }
                        continue;
                    }
                    if self.streamer.complete(request, true) {
                        self.resident_sizes.insert(request.cell, bytes);
                        self.resident_memory.insert(request.cell, memory);
                        for object in &scene.objects {
                            self.owners.insert(object.id, request.cell);
                        }
                        self.cells.insert(request.cell, scene);
                        update.loaded.push(request.cell);
                        if let Some(start) = submitted {
                            update.load_latencies.push((request.cell, start.elapsed()));
                        }
                    }
                }
                LoadOutcome::Failed(error) => {
                    if self.streamer.complete(request, false) {
                        self.failed.insert(request.cell, error.clone());
                        update.failed.push((request.cell, error));
                    }
                }
                LoadOutcome::Cancelled => {
                    self.streamer.complete(request, false);
                }
            }
        }
        for request in plan.requests {
            match request.action {
                StreamAction::Load => {
                    if !self.loader.has_capacity() {
                        self.streamer.complete(request, false);
                        update.deferred_loads.push(request.cell);
                        continue;
                    }
                    let submitted = Instant::now();
                    if let Err(error) = self.loader.submit(request) {
                        self.streamer.complete(request, false);
                        update.failed.push((request.cell, error));
                    } else {
                        self.submitted.insert(request.ticket, submitted);
                        submitted_count += 1;
                    }
                }
                StreamAction::Unload => {
                    if self.streamer.complete(request, true) {
                        if let Some(scene) = self.cells.remove(&request.cell) {
                            self.resident_sizes.remove(&request.cell);
                            self.resident_memory.remove(&request.cell);
                            for object in scene.objects {
                                self.owners.remove(&object.id);
                            }
                        }
                        update.unloaded.push(request.cell);
                    }
                }
            }
        }
        self.metrics
            .record(submitted_count, cancelled_count, &update);
        Ok(update)
    }

    pub fn shutdown(self) -> Result<(), String> {
        self.loader.shutdown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn predictive_world_prefetches_and_reverses_under_cell_budget() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-prediction-{nonce}"));
        let scene = Scene {
            objects: [-19., 1., 21.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cell".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let mut world = StreamedWorld::with_byte_budget(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 2,
                max_in_flight: 2,
            },
            1_000_000,
        )
        .unwrap();
        assert!(world.set_load_workers(0).is_err());
        world.set_load_workers(2).unwrap();
        let prediction = crate::WorldPrediction {
            horizon_seconds: 2.,
            samples: 2,
        };
        world
            .update_predicted(
                &[crate::WorldObserverMotion {
                    position: [1., 1.],
                    velocity: [10., 0.],
                }],
                prediction,
                &BTreeSet::new(),
            )
            .unwrap();
        assert!(world.set_load_workers(1).is_err());
        let current = CellCoord { x: 0, z: 0 };
        let forward = CellCoord { x: 2, z: 0 };
        let backward = CellCoord { x: -2, z: 0 };
        let wait = |world: &mut StreamedWorld, velocity, wanted, unwanted| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world
                    .update_predicted(
                        &[crate::WorldObserverMotion {
                            position: [1., 1.],
                            velocity: [velocity, 0.],
                        }],
                        prediction,
                        &BTreeSet::new(),
                    )
                    .unwrap();
                assert!(update.failed.is_empty());
                if world.cells().contains_key(&current)
                    && world.cells().contains_key(&wanted)
                    && !world.cells().contains_key(&unwanted)
                {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        wait(&mut world, 10., forward, backward);
        wait(&mut world, -10., backward, forward);
        let mut governor = crate::WorldMemoryGovernor::new(crate::WorldMemoryPolicy {
            min_bytes: *world.resident_memory.get(&current).unwrap(),
            max_bytes: 1_000_000,
            reserve_bytes: 1_000_000,
            recovery_step_bytes: 1_000_000,
            recovery_samples: 2,
        })
        .unwrap();
        for cycle in 0..6 {
            let decision = world.apply_memory_pressure(&mut governor, 0);
            assert!(decision.below_reserve);
            let velocity = if cycle % 2 == 0 { 10. } else { -10. };
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world
                    .update_predicted(
                        &[crate::WorldObserverMotion {
                            position: [1., 1.],
                            velocity: [velocity, 0.],
                        }],
                        prediction,
                        &BTreeSet::new(),
                    )
                    .unwrap();
                assert!(update.failed.is_empty());
                if world.cells().len() == 1
                    && world.cells().contains_key(&current)
                    && world.diagnostics().pending_loads == 0
                {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert_eq!(
                world
                    .apply_memory_pressure(&mut governor, 2_000_000)
                    .budget_bytes,
                decision.budget_bytes
            );
            assert_eq!(
                world
                    .apply_memory_pressure(&mut governor, 2_000_000)
                    .budget_bytes,
                1_000_000
            );
            if velocity > 0. {
                wait(&mut world, velocity, forward, backward);
            } else {
                wait(&mut world, velocity, backward, forward);
            }
        }
        let before = world.diagnostics();
        assert!(world
            .update_predicted(&[], prediction, &BTreeSet::new())
            .is_err());
        assert_eq!(world.diagnostics(), before);
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pinned_source_keeps_moving_physics_and_destination_collision_resident() {
        use gana_core::{BoxBody, BoxCollider};
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-pinned-physics-{nonce}"));
        let scene = Scene {
            objects: [(1, [9., 8., 1.]), (2, [30., 4., 1.])]
                .into_iter()
                .map(|(id, position)| SceneObject {
                    id,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: format!("Object {id}"),
                    transform: Transform {
                        position,
                        ..Default::default()
                    },
                })
                .collect(),
            box_colliders: vec![
                BoxCollider {
                    object: 1,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: Some(BoxBody::default()),
                },
                BoxCollider {
                    object: 2,
                    half_extents: [0.5, 10., 10.],
                    trigger: false,
                    body: None,
                },
            ],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 2,
                max_in_flight: 2,
            },
        )
        .unwrap();
        let source = CellCoord { x: 0, z: 0 };
        let destination = CellCoord { x: 3, z: 0 };
        let pins = [source].into();
        let wait = |world: &mut StreamedWorld, pinned: &BTreeSet<CellCoord>, want_source: bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world.update_observers_pinned(&[[30., 1.]], pinned).unwrap();
                assert!(update.failed.is_empty());
                if world.cells().contains_key(&source) == want_source
                    && world.cells().contains_key(&destination)
                {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        wait(&mut world, &pins, true);
        let mut play = crate::PlaySession::new_streamed_with_colliders(
            &world.snapshot().unwrap(),
            [0., 20., 0.],
            &[1, 2].into(),
        )
        .unwrap();
        play.set_box_velocity(1, [30., 0., 0.]).unwrap();
        for _ in 0..60 {
            play.advance(1. / 60.).unwrap();
        }
        let stopped = play.box_state(1).unwrap();
        assert!(
            stopped.position[0] > 25. && stopped.position[0] < 29.1,
            "{stopped:?}"
        );
        play.replace_streamed_static_scene(&world.snapshot().unwrap())
            .unwrap();
        assert_eq!(play.box_state(1).unwrap(), stopped);
        wait(&mut world, &BTreeSet::new(), false);
        play.replace_streamed_static_scene(&world.snapshot().unwrap())
            .unwrap();
        assert!(play.box_state(1).is_none());
        wait(&mut world, &pins, true);
        play.replace_streamed_static_scene(&world.snapshot().unwrap())
            .unwrap();
        assert_eq!(play.box_state(1).unwrap(), stopped);
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pinned_cells_obey_memory_budgets_without_changing_residency_on_failure() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-pinned-budget-{nonce}"));
        let scene = Scene {
            objects: [1., 21.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cell".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let config = StreamConfig {
            load_distance: 2.,
            unload_distance: 4.,
            max_resident: 2,
            max_in_flight: 2,
        };
        let mut world = StreamedWorld::with_memory_budget(bundle, config, 1).unwrap();
        let before = world.diagnostics();
        assert!(world
            .update_observers_pinned(&[[1., 1.]], &[CellCoord { x: 9, z: 0 }].into())
            .is_err());
        assert_eq!(world.diagnostics(), before);
        let pins = [CellCoord { x: 2, z: 0 }].into();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match world.update_observers_pinned(&[[1., 1.]], &pins) {
                Err(error) => {
                    assert!(error.contains("exceeds the streaming budget"));
                    break;
                }
                Ok(update) => assert!(update.failed.is_empty()),
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(world.cells().is_empty());
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn edited_cell_cannot_escape_catalog_coverage() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-cell-coverage-{nonce}"));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cell".into(),
                transform: Transform {
                    position: [1., 0., 1.],
                    ..Default::default()
                },
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let original = bundle.store.load(cell).unwrap();
        let mut edited = original.clone();
        edited.objects[0].transform.position[0] = 8.;
        bundle.store.save(cell, &edited).unwrap();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !world.failed_cells().contains_key(&cell) {
            world.update([1., 1.]).unwrap();
            assert!(world.cells().is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            world.failed_cells()[&cell],
            "World cell exceeds catalog coverage"
        );
        world.store.save(cell, &original).unwrap();
        assert!(world.retry_failed_cell(cell));
        while !world.cells().contains_key(&cell) {
            assert!(world.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conflicting_shared_assets_are_rejected_before_installation() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-shared-world-{nonce}"));
        let mut scene = Scene::default();
        let mesh = gana_core::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let asset = scene
            .add_asset(gana_core::MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        for (id, x) in [(1, 1.), (2, 11.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: "Triangle".into(),
                transform: Transform {
                    position: [x, 0., 1.],
                    ..Default::default()
                },
            });
        }
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let store = bundle.store.clone();
        let second = CellCoord { x: 1, z: 0 };
        let original = store.load(second).unwrap();
        let mut edited = original.clone();
        edited.assets[0].name = "Conflicting name".into();
        store.save(second, &edited).unwrap();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 20.,
                max_resident: 2,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while world.cells.len() != 1 {
            world.update([1., 1.]).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        while !world.failed.contains_key(&second) {
            world.update([11., 1.]).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(world.failed[&second], "Conflicting world mesh assets");
        assert_eq!(world.cells.len(), 1);
        world.snapshot().unwrap();
        store.save(second, &original).unwrap();
        assert!(world.retry_failed_cell(second));
        while world.cells.len() != 2 {
            world.update([11., 1.]).unwrap();
            assert!(world.failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.snapshot().unwrap();
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refresh_unloaded_cell_rechecks_cached_budget_after_disk_edit() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-refresh-world-{nonce}"));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Long".repeat(100),
                transform: Transform {
                    position: [1., 0., 1.],
                    ..Default::default()
                },
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let store = bundle.store.clone();
        let cell = CellCoord { x: 0, z: 0 };
        let mut smaller = store.load(cell).unwrap();
        smaller.objects[0].name = "Short".into();
        let budget = gana_core::scene_io::encode(&smaller).unwrap().len() as u64;
        assert!(store.serialized_size(cell).unwrap() > budget);
        let mut world = StreamedWorld::with_byte_budget(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 1,
                max_in_flight: 1,
            },
            budget,
        )
        .unwrap();
        world.update([1., 1.]).unwrap();
        assert!(world.budget_excluded().contains(&cell));
        store.save(cell, &smaller).unwrap();
        world.update([1., 1.]).unwrap();
        assert!(world.budget_excluded().contains(&cell));
        world.refresh_unloaded_cell(cell).unwrap();
        assert!(world
            .refresh_unloaded_cell(CellCoord { x: 99, z: 99 })
            .is_err());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = world.update([1., 1.]).unwrap();
            assert!(update.failed.is_empty());
            if world.cells.contains_key(&cell) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(world.cells[&cell], smaller);
        assert!(world.refresh_unloaded_cell(cell).is_err());
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelled_worker_slot_defers_new_cell_without_reporting_failure() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-deferred-world-{nonce}"));
        let scene = Scene {
            objects: [1., 11.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cell".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let store = bundle.store.clone();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 1.,
                unload_distance: 2.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let (started, wait_start) = std::sync::mpsc::channel();
        let (release, wait_release) = std::sync::mpsc::channel();
        let mut first = true;
        world.loader = WorldLoader::new_cancellable(1, move |request, cancelled| {
            if first {
                first = false;
                started.send(()).unwrap();
                wait_release.recv().unwrap();
                if cancelled() {
                    return Err("cancelled".into());
                }
            }
            store.load_with_size_cancellable(request.cell, cancelled)
        })
        .unwrap();
        world.update([1., 1.]).unwrap();
        wait_start.recv_timeout(Duration::from_secs(2)).unwrap();
        let moved = world.update([11., 1.]).unwrap();
        assert!(moved.failed.is_empty());
        assert_eq!(moved.deferred_loads, vec![CellCoord { x: 1, z: 0 }]);
        assert_eq!(world.stream_metrics().deferred_loads, 1);
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = world.update([11., 1.]).unwrap();
            assert!(update.failed.is_empty());
            if world.cells.contains_key(&CellCoord { x: 1, z: 0 }) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(!world.cells.contains_key(&CellCoord { x: 0, z: 0 }));
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn decoded_memory_budget_evicts_far_cells_and_rejects_oversized_cells() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-memory-budget-{nonce}"));
        let scene = Scene {
            objects: [1., 11., 21.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cell".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let cells = [0, 1, 2].map(|x| CellCoord { x, z: 0 });
        let budget = cells
            .iter()
            .map(|&c| bundle.store.load(c).unwrap().estimated_heap_bytes())
            .max()
            .unwrap();
        let config = StreamConfig {
            load_distance: 30.,
            unload_distance: 40.,
            max_resident: 3,
            max_in_flight: 2,
        };
        let mut world = StreamedWorld::with_memory_budget(bundle, config, budget).unwrap();
        for (position, expected) in [([1., 1.], cells[0]), ([21., 1.], cells[2])] {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world.update(position).unwrap();
                assert!(update.failed.is_empty());
                assert_eq!(update.loaded.len(), update.load_latencies.len());
                assert!(world.resident_estimated_bytes() <= budget);
                assert_eq!(world.diagnostics().resident_cells, world.cells().len());
                if world.cells().contains_key(&expected) && world.budget_excluded().len() == 2 {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }
        world.shutdown().unwrap();
        let bundle = WorldBundle::open(&root).unwrap();
        let mut tiny = StreamedWorld::with_memory_budget(bundle, config, 1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            tiny.update([1., 1.]).unwrap();
            assert!(tiny.cells().is_empty());
            if tiny.budget_excluded().len() == 3 {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        for detail in tiny.budget_exclusion_details().values() {
            assert!(detail.estimated_required.is_some_and(|bytes| bytes > 1));
            assert_eq!(detail.estimated_available, Some(1));
            assert_eq!(detail.serialized_available, None);
        }
        let previous = tiny.budget_exclusion_details().clone();
        assert!(tiny.update([f64::MAX, 0.]).is_err());
        assert_eq!(tiny.budget_exclusion_details(), &previous);
        assert_eq!(tiny.stream_metrics().budget_rejected, 3);
        tiny.shutdown().unwrap();
        let bundle = WorldBundle::open(&root).unwrap();
        let mut serialized = StreamedWorld::with_byte_budget(bundle, config, 1).unwrap();
        serialized.update([1., 1.]).unwrap();
        assert_eq!(serialized.budget_exclusion_details().len(), 3);
        for detail in serialized.budget_exclusion_details().values() {
            assert!(detail.serialized_required.is_some_and(|bytes| bytes > 1));
            assert_eq!(detail.serialized_available, Some(1));
        }
        serialized.shutdown().unwrap();
        let bundle = WorldBundle::open(&root).unwrap();
        let first_size = bundle.store.serialized_size(cells[0]).unwrap();
        let mut capped = StreamedWorld::with_byte_budget(
            bundle,
            StreamConfig {
                max_resident: 1,
                ..config
            },
            first_size,
        )
        .unwrap();
        capped.update([1., 1.]).unwrap();
        assert!(capped.budget_excluded().is_empty());
        capped.shutdown().unwrap();
        let bundle = WorldBundle::open(&root).unwrap();
        let mut shared = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 2,
                max_in_flight: 2,
            },
        )
        .unwrap();
        let mut origin = gana_core::WorldOrigin::new(100., 200.).unwrap();
        origin.rebase([1000., 0., 0.]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = shared
                .update_local_observers(&origin, &[[-999., 0., 1.], [-979., 0., 1.]])
                .unwrap();
            assert!(update.failed.is_empty());
            if shared.cells().len() == 2 {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(shared.cells().contains_key(&cells[0]));
        assert!(shared.cells().contains_key(&cells[2]));
        let bounds = shared
            .local_cell_bounds(cells[0], &origin)
            .unwrap()
            .unwrap();
        assert!(bounds[0][0] <= -999. && bounds[1][0] >= -999.);
        assert!(shared
            .local_cell_bounds(CellCoord { x: 99, z: 0 }, &origin)
            .unwrap()
            .is_none());
        let before = shared.diagnostics();
        assert!(shared
            .update_local_observers(&origin, &[[f32::NAN, 0., 0.]])
            .is_err());
        assert_eq!(shared.diagnostics(), before);
        assert!(shared.set_budgets(Some(0), None).is_err());
        shared.set_budgets(None, Some(1)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            shared.update_observers(&[[1., 1.], [21., 1.]]).unwrap();
            if shared.cells().is_empty() && shared.budget_excluded().len() == 2 {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        shared.set_budgets(None, None).unwrap();
        let observers: Vec<_> = (0..100)
            .flat_map(|i| {
                [
                    [1. + f64::from(i) * 0.001, 1.],
                    [21. + f64::from(i) * 0.001, 1.],
                ]
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            shared.update_observers(&observers).unwrap();
            if shared.cells().len() == 2 {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(shared.budget_excluded().is_empty());
        assert!(shared.update_observers(&[[f64::NAN, 0.]]).is_err());
        shared.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_cells_reject_global_ui_documents() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-cell-ui-{nonce}"));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cell".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let mut payload = bundle.store.load(cell).unwrap();
        payload.visual_ui = Some("gana-ui 1\n".into());
        bundle.store.save(cell, &payload).unwrap();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = world.update([1., 1.]).unwrap();
            assert!(world.cells().is_empty());
            if !update.failed.is_empty() {
                assert_eq!(world.failed_cells().get(&cell), Some(&update.failed[0].1));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        payload.visual_ui = None;
        payload.continuous_box_collisions = true;
        world.store.save(cell, &payload).unwrap();
        assert!(world.retry_failed_cell(cell));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !world.failed_cells().contains_key(&cell) {
            world.update([1., 1.]).unwrap();
            assert!(world.cells().is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        payload.continuous_box_collisions = false;
        world.store.save(cell, &payload).unwrap();
        assert!(!world.retry_failed_cell(CellCoord { x: 99, z: 0 }));
        assert!(world.retry_failed_cell(cell));
        assert!(world.failed_cells().is_empty());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !world.cells().contains_key(&cell) {
            assert!(world.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_cells_reject_global_documents() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-cell-ui-{nonce}"));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cell".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let mut payload = bundle.store.load(cell).unwrap();
        payload.cinematic_timeline = Some("gana-cinematic 1\n".into());
        bundle.store.save(cell, &payload).unwrap();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = world.update([1., 1.]).unwrap();
            assert!(world.cells().is_empty());
            if !update.failed.is_empty() {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn byte_budget_prefers_near_cells_and_releases_space_on_move() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gana-budget-{nonce}"));
        let scene = Scene {
            objects: [1., 11., 21.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Cell".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        let second = CellCoord { x: 1, z: 0 };
        let third = CellCoord { x: 2, z: 0 };
        let sizes: Vec<_> = [first, second, third]
            .map(|cell| bundle.store.serialized_size(cell).unwrap())
            .into();
        let budget = *sizes.iter().max().unwrap();
        assert!(sizes.iter().sum::<u64>() > budget);
        let mut world = StreamedWorld::with_byte_budget(
            bundle,
            StreamConfig {
                load_distance: 30.,
                unload_distance: 40.,
                max_resident: 3,
                max_in_flight: 2,
            },
            budget,
        )
        .unwrap();
        assert_eq!(
            world.cell_diagnostics(first).unwrap().state,
            WorldCellState::Unloaded
        );
        assert!(world
            .cell_diagnostics(CellCoord { x: 999, z: 999 })
            .is_none());
        world.update([1., 1.]).unwrap();
        let loading = world.cell_diagnostics(first).unwrap();
        assert_eq!(loading.state, WorldCellState::Loading);
        assert!(loading.ticket.is_some());
        for (position, expected) in [([1., 1.], first), ([21., 1.], third)] {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world.update(position).unwrap();
                assert!(update.failed.is_empty());
                assert!(world.resident_serialized_bytes() <= budget);
                if world.cells().contains_key(&expected) {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert_eq!(world.cells().len(), 1);
            assert_eq!(world.budget_excluded().len(), 2);
            let resident = world.cell_diagnostics(expected).unwrap();
            assert_eq!(resident.state, WorldCellState::Resident);
            assert!(resident.serialized_bytes.is_some());
            for &excluded in world.budget_excluded() {
                let diagnostics = world.cell_diagnostics(excluded).unwrap();
                assert_eq!(diagnostics.state, WorldCellState::BudgetExcluded);
                assert!(diagnostics.exclusion.unwrap().serialized_required.is_some());
            }
        }
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streamed_world_installs_unloads_and_retries_repaired_cells() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-streamed-world-{}-{nonce}",
            std::process::id()
        ));
        let scene = Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Cube".into(),
                transform: Transform {
                    position: [1., 0., 1.],
                    ..Default::default()
                },
            }],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        std::fs::write(root.join("cell_0_0.gana"), "invalid").unwrap();
        let store = bundle.store.clone();
        let mut world = StreamedWorld::new(
            bundle,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let wait_for = |world: &mut StreamedWorld, want_failure: bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world.update([1., 1.]).unwrap();
                if (want_failure && !update.failed.is_empty())
                    || (!want_failure && !update.loaded.is_empty())
                {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        wait_for(&mut world, true);
        let failed = world.cell_diagnostics(cell).unwrap();
        assert_eq!(failed.state, WorldCellState::Failed);
        assert!(failed.error.is_some());
        assert!(world.update([1., 1.]).unwrap().failed.is_empty());
        store.save(cell, &scene).unwrap();
        world.retry_failed();
        assert_eq!(
            world.cell_diagnostics(cell).unwrap().state,
            WorldCellState::Unloaded
        );
        wait_for(&mut world, false);
        assert_eq!(world.cells()[&cell].objects[0].id, 1);
        assert_eq!(world.snapshot().unwrap().objects, scene.objects);
        assert_eq!(world.update([100., 100.]).unwrap().unloaded, vec![cell]);
        assert!(world.cells().is_empty());
        assert!(world.snapshot().unwrap().objects.is_empty());
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
