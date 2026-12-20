use crate::WorldLoader;
use gana_core::{scene_io, CellCoord, Scene, WorldPartition, MAX_WORLD_INDEX_BYTES};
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

    pub fn load(&self, cell: CellCoord) -> Result<Scene, String> {
        let file = std::fs::File::open(self.path(cell)).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > scene_io::MAX_SCENE_BYTES {
            return Err("World cell exceeds scene size limit".into());
        }
        let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
        scene_io::decode(text)
    }

    /// Replace the cell file atomically after validating the scene.
    pub fn save(&self, cell: CellCoord, scene: &Scene) -> Result<(), String> {
        scene_io::save(&self.path(cell), scene)
    }

    pub fn loader(self, capacity: usize) -> Result<WorldLoader<Scene>, String> {
        WorldLoader::new(capacity, move |request| self.load(request.cell))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadOutcome, StreamAction, StreamConfig, WorldStreamer};
    use gana_core::{PartitionBounds, WorldPartition};
    use std::time::{Duration, Instant, SystemTime};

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
