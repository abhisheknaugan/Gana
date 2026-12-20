use crate::{LoadOutcome, StreamAction, StreamConfig, WorldBundle, WorldLoader, WorldStreamer};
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
    loader: WorldLoader<Scene>,
    cells: BTreeMap<CellCoord, Scene>,
    owners: HashMap<u64, CellCoord>,
    failed: BTreeSet<CellCoord>,
}

impl StreamedWorld {
    pub fn new(bundle: WorldBundle, config: StreamConfig) -> Result<Self, String> {
        let streamer = WorldStreamer::for_catalog(&bundle.catalog, config)?;
        let loader = bundle.store.loader(config.max_in_flight)?;
        Ok(Self {
            global: bundle.global,
            catalog: bundle.catalog,
            streamer,
            loader,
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

    /// Assemble a scene for consumers that need a single snapshot, such as the editor preview.
    pub fn snapshot(&self) -> Result<Scene, String> {
        gana_core::WorldSceneCells::combine(&self.global, self.cells.values())
    }

    /// Retry cells whose files failed to load after the caller repairs them.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }

    /// Call from the owning thread. File IO runs on the loader thread.
    pub fn update(&mut self, observer: [f64; 2]) -> Result<WorldUpdate, String> {
        let plan = self
            .streamer
            .plan_catalog_excluding(&self.catalog, observer, &self.failed)?;
        let mut update = WorldUpdate::default();
        for request in plan.cancelled {
            if request.action == StreamAction::Load {
                self.loader.cancel(request.ticket);
            }
        }
        while let Some(result) = self.loader.poll() {
            let request = result.request;
            match result.outcome {
                LoadOutcome::Loaded(scene) => {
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
