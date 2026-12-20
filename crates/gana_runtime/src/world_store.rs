use crate::WorldLoader;
use gana_core::{
    scene_io, CellCoord, Scene, WorldCellCatalog, WorldPartition, WorldSceneCells,
    MAX_WORLD_INDEX_BYTES,
};
use std::io::Read;
use std::path::{Path, PathBuf};

/// One versioned Gana scene per horizontal cell. Cell coordinates determine the filename.
#[derive(Clone, Debug)]
pub struct WorldCellStore {
    root: PathBuf,
}

impl WorldCellStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref().canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() {
            return Err("World cell root is not a directory".into());
        }
        Ok(Self { root })
    }

    pub fn create(root: impl AsRef<Path>) -> Result<Self, String> {
        std::fs::create_dir_all(root.as_ref()).map_err(|e| e.to_string())?;
        Self::open(root)
    }

    fn path(&self, cell: CellCoord) -> PathBuf {
        self.root.join(format!("cell_{}_{}.gana", cell.x, cell.z))
    }

    pub fn load_index(&self) -> Result<WorldPartition, String> {
        let file =
            std::fs::File::open(self.root.join("world.gana-index")).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(MAX_WORLD_INDEX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_WORLD_INDEX_BYTES {
            return Err("World index exceeds limits".into());
        }
        WorldPartition::decode(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
    }

    pub fn save_index(&self, index: &WorldPartition) -> Result<(), String> {
        scene_io::save_text(&self.root.join("world.gana-index"), &index.encode()?)
    }

    pub fn load_catalog(&self) -> Result<WorldCellCatalog, String> {
        let file =
            std::fs::File::open(self.root.join("world.gana-catalog")).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(MAX_WORLD_INDEX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_WORLD_INDEX_BYTES {
            return Err("World catalog exceeds limits".into());
        }
        WorldCellCatalog::decode(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
    }

    pub fn load(&self, cell: CellCoord) -> Result<Scene, String> {
        self.load_with_size(cell).map(|(scene, _)| scene)
    }

    /// The size of the serialized file, not the decoded scene's heap usage.
    pub fn serialized_size(&self, cell: CellCoord) -> Result<u64, String> {
        let size = std::fs::metadata(self.path(cell))
            .map_err(|e| e.to_string())?
            .len();
        if size > scene_io::MAX_SCENE_BYTES as u64 {
            return Err("World cell exceeds scene size limit".into());
        }
        Ok(size)
    }

    /// Read the actual bytes so a changed file cannot bypass a caller's budget.
    pub fn load_with_size(&self, cell: CellCoord) -> Result<(Scene, u64), String> {
        let file = std::fs::File::open(self.path(cell)).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > scene_io::MAX_SCENE_BYTES {
            return Err("World cell exceeds scene size limit".into());
        }
        let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
        let scene = scene_io::decode(text)?;
        Ok((scene, bytes.len() as u64))
    }

    /// Replace the cell file atomically after validating the scene.
    pub fn save(&self, cell: CellCoord, scene: &Scene) -> Result<(), String> {
        scene_io::save(&self.path(cell), scene)
    }

    pub fn loader(self, capacity: usize) -> Result<WorldLoader<Scene>, String> {
        WorldLoader::new(capacity, move |request| self.load(request.cell))
    }
}

/// A world bundle has one global scene, a catalog and one scene file per owned cell.
pub struct WorldBundle {
    pub store: WorldCellStore,
    pub catalog: WorldCellCatalog,
    pub global: Scene,
}

impl WorldBundle {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let store = WorldCellStore::open(root)?;
        let catalog = store.load_catalog()?;
        let file =
            std::fs::File::open(store.root.join("global.gana")).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > scene_io::MAX_SCENE_BYTES {
            return Err("Global scene exceeds size limit".into());
        }
        let global = scene_io::decode(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
        if !global.objects.is_empty()
            || !global.assets.is_empty()
            || !global.box_colliders.is_empty()
            || !global.prefab_links.is_empty()
            || !global.terrains.is_empty()
            || !global.lod_chains.is_empty()
            || !global.asset_sources.is_empty()
        {
            return Err("World global scene contains cell data".into());
        }
        Ok(Self {
            store,
            catalog,
            global,
        })
    }

    /// Export to a new directory. Existing directories are never overwritten.
    /// The catalog is written last. On failure the incomplete directory is left for inspection.
    pub fn export_new(
        root: impl AsRef<Path>,
        scene: &Scene,
        cell_size: f64,
    ) -> Result<Self, String> {
        let split = WorldSceneCells::split(scene, cell_size)?;
        let catalog = split.catalog()?;
        let text = catalog.encode()?;
        std::fs::create_dir(root.as_ref())
            .map_err(|e| format!("Could not create new world directory: {e}"))?;
        let store = WorldCellStore::open(root.as_ref())?;
        let write = || -> Result<(), String> {
            scene_io::save(&store.root.join("global.gana"), &split.global)?;
            for (&cell, scene) in &split.cells {
                store.save(cell, scene)?;
            }
            scene_io::save_text(&store.root.join("world.gana-catalog"), &text)
        };
        write().map_err(|e| format!("Incomplete world at {}: {e}", store.root.display()))?;
        Self::open(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadOutcome, StreamAction, StreamConfig, WorldStreamer};
    use gana_core::{PartitionBounds, WorldPartition};
    use std::time::{Duration, Instant, SystemTime};

    #[test]
    fn world_bundle_exports_and_streams_overhanging_hierarchies() {
        use gana_core::{SceneObject, Transform};
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-world-bundle-{}-{nonce}", std::process::id()));
        let make = |id, parent, x| SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 1.],
                ..Default::default()
            },
        };
        let scene = Scene {
            objects: vec![make(1, None, -29.), make(2, Some(1), 43.)],
            point_lights: vec![Default::default()],
            ..Default::default()
        };
        let bundle = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        assert!(WorldBundle::export_new(&root, &scene, 10.).is_err());
        assert_eq!(bundle.global.point_lights, scene.point_lights);
        assert!(bundle.global.objects.is_empty());
        let mut stream = WorldStreamer::for_catalog(
            &bundle.catalog,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let request = stream
            .plan_catalog(&bundle.catalog, [14., 1.])
            .unwrap()
            .requests[0];
        assert_eq!(request.cell, CellCoord { x: -3, z: 0 });
        let cell = bundle.store.load(request.cell).unwrap();
        assert_eq!(cell.objects, scene.objects);
        assert!(stream.complete(request, true));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cell_scene_round_trips_through_background_loader() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-world-store-{}-{nonce}", std::process::id()));
        let store = WorldCellStore::create(&root).unwrap();
        let cell = CellCoord { x: -3, z: 8 };
        let scene = Scene {
            visual_graph: Some("gana-graph 1\nnode 1 start\n".into()),
            ..Default::default()
        };
        store.save(cell, &scene).unwrap();
        assert_eq!(store.load(cell).unwrap(), scene);
        assert!(store.load(CellCoord { x: 1, z: 1 }).is_err());
        let mut partition = WorldPartition::new(10.).unwrap();
        partition
            .insert(1, PartitionBounds::new([-29., 81.], [-28., 82.]).unwrap())
            .unwrap();
        store.save_index(&partition).unwrap();
        let partition = store.load_index().unwrap();
        let mut streamer = WorldStreamer::new(
            &partition,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 8.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let mut loader = store.loader(2).unwrap();
        let request = streamer.plan(&partition, [-29., 81.]).unwrap().requests[0];
        assert_eq!(request.cell, cell);
        assert_eq!(request.action, StreamAction::Load);
        loader.submit(request).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = loader.poll() {
                assert_eq!(result.request, request);
                assert_eq!(result.outcome, LoadOutcome::Loaded(scene));
                assert!(streamer.complete(result.request, true));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        loader.shutdown().unwrap();
        assert_eq!(streamer.resident().collect::<Vec<_>>(), vec![cell]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
