use crate::{
    LoadOutcome, StreamAction, StreamConfig, WorldBundle, WorldCellStore, WorldLoader,
    WorldStreamer,
};
use gana_core::{CellCoord, Scene, WorldCellCatalog};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Default)]
pub struct WorldUpdate {
    pub loaded: Vec<CellCoord>,
    pub unloaded: Vec<CellCoord>,
    pub failed: Vec<(CellCoord, String)>,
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
    file_sizes: BTreeMap<CellCoord, u64>,
    resident_sizes: BTreeMap<CellCoord, u64>,
    budget_excluded: BTreeSet<CellCoord>,
    cells: BTreeMap<CellCoord, Scene>,
    owners: HashMap<u64, CellCoord>,
    failed: BTreeSet<CellCoord>,
}

impl StreamedWorld {
    pub fn new(bundle: WorldBundle, config: StreamConfig) -> Result<Self, String> {
        Self::with_budget(bundle, config, None)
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
        Self::with_budget(bundle, config, Some(max_bytes))
    }

    fn with_budget(
        bundle: WorldBundle,
        config: StreamConfig,
        byte_budget: Option<u64>,
    ) -> Result<Self, String> {
        let streamer = WorldStreamer::for_catalog(&bundle.catalog, config)?;
        let store = bundle.store;
        let worker_store = store.clone();
        let loader = WorldLoader::new(config.max_in_flight, move |request| {
            worker_store.load_with_size(request.cell)
        })?;
        Ok(Self {
            global: bundle.global,
            catalog: bundle.catalog,
            streamer,
            loader,
            store,
            config,
            byte_budget,
            file_sizes: BTreeMap::new(),
            resident_sizes: BTreeMap::new(),
            budget_excluded: BTreeSet::new(),
            cells: BTreeMap::new(),
            owners: HashMap::new(),
            failed: BTreeSet::new(),
        })
    }

    pub fn global(&self) -> &Scene {
        &self.global
    }
    pub fn cells(&self) -> &BTreeMap<CellCoord, Scene> {
        &self.cells
    }

    pub fn resident_serialized_bytes(&self) -> u64 {
        self.resident_sizes.values().sum()
    }

    pub fn budget_excluded(&self) -> &BTreeSet<CellCoord> {
        &self.budget_excluded
    }

    /// Assemble a scene for consumers that need a single snapshot, such as the editor preview.
    pub fn snapshot(&self) -> Result<Scene, String> {
        gana_core::WorldSceneCells::combine(&self.global, self.cells.values())
    }

    /// Retry cells whose files failed to load after the caller repairs them.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
        self.file_sizes.clear();
    }

    fn select_budget(&mut self, observer: [f64; 2]) -> Result<(), String> {
        self.budget_excluded.clear();
        let Some(budget) = self.byte_budget else {
            return Ok(());
        };
        let mut candidates = Vec::new();
        for cell in self.catalog.near(observer, self.config.unload_distance)? {
            let Some(bounds) = self.catalog.coverage(cell) else {
                continue;
            };
            let dx = (bounds.min[0] - observer[0])
                .max(0.)
                .max(observer[0] - bounds.max[0]);
            let dz = (bounds.min[1] - observer[1])
                .max(0.)
                .max(observer[1] - bounds.max[1]);
            let distance = dx.hypot(dz);
            let limit = if self.streamer.retains(cell) {
                self.config.unload_distance
            } else {
                self.config.load_distance
            };
            if distance <= limit && !self.failed.contains(&cell) {
                candidates.push((distance, cell));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut available = budget;
        for (_, cell) in candidates {
            let size = self.resident_sizes.get(&cell).copied().or_else(|| {
                self.file_sizes.get(&cell).copied().or_else(|| {
                    let size = self.store.serialized_size(cell).ok()?;
                    self.file_sizes.insert(cell, size);
                    Some(size)
                })
            });
            // Let the loader report missing or invalid files.
            if let Some(size) = size {
                if size > available {
                    self.budget_excluded.insert(cell);
                } else {
                    available -= size;
                }
            }
        }
        Ok(())
    }

    /// Call from the owning thread. File IO runs on the loader thread.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<WorldUpdate, String> {
        self.select_budget(observer)?;
        let excluded = self.failed.union(&self.budget_excluded).copied().collect();
        let plan = self
            .streamer
            .plan_catalog_excluding(&self.catalog, observer, &excluded)?;
        let mut update = WorldUpdate::default();
        for request in plan.cancelled {
            if request.action == StreamAction::Load {
                self.loader.cancel(request.ticket);
            }
        }
        while let Some(result) = self.loader.poll() {
            let request = result.request;
            match result.outcome {
                LoadOutcome::Loaded((scene, bytes)) => {
                    self.file_sizes.insert(request.cell, bytes);
                    if self.byte_budget.is_some_and(|limit| {
                        bytes > limit.saturating_sub(self.resident_serialized_bytes())
                    }) {
                        self.streamer.complete(request, false);
                        continue;
                    }
                    let valid = scene.point_lights.is_empty()
                        && scene.spot_lights.is_empty()
                        && scene.visual_graph.is_none()
                        && scene
                            .objects
                            .iter()
                            .all(|o| !self.owners.contains_key(&o.id));
                    if !valid {
                        if self.streamer.complete(request, false) {
                            self.failed.insert(request.cell);
                            update.failed.push((
                                request.cell,
                                "Cell contains global data or duplicate object IDs".into(),
                            ));
                        }
                        continue;
                    }
                    if self.streamer.complete(request, true) {
                        self.resident_sizes.insert(request.cell, bytes);
                        for object in &scene.objects {
                            self.owners.insert(object.id, request.cell);
                        }
                        self.cells.insert(request.cell, scene);
                        update.loaded.push(request.cell);
                    }
                }
                LoadOutcome::Failed(error) => {
                    if self.streamer.complete(request, false) {
                        self.failed.insert(request.cell);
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
                    if let Err(error) = self.loader.submit(request) {
                        self.streamer.complete(request, false);
                        update.failed.push((request.cell, error));
                    }
                }
                StreamAction::Unload => {
                    if self.streamer.complete(request, true) {
                        if let Some(scene) = self.cells.remove(&request.cell) {
                            self.resident_sizes.remove(&request.cell);
                            for object in scene.objects {
                                self.owners.remove(&object.id);
                            }
                        }
                        update.unloaded.push(request.cell);
                    }
                }
            }
        }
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
        assert!(world.update([1., 1.]).unwrap().failed.is_empty());
        store.save(cell, &scene).unwrap();
        world.retry_failed();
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
