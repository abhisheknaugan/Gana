use crate::WorldLoader;
use gana_core::{scene_io, CellCoord, Scene, WorldCellCatalog, WorldPartition, WorldSceneCells};
use std::io::{BufReader, BufWriter, Read, Write};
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

    fn bundle_path(&self, cell: CellCoord) -> PathBuf {
        self.root.join(format!("cell_{}_{}.bundle", cell.x, cell.z))
    }

    fn is_bundle(&self, cell: CellCoord) -> Result<bool, String> {
        let exists = |path: &Path, directory: bool| match std::fs::symlink_metadata(path) {
            Ok(metadata) if directory && metadata.file_type().is_dir() => Ok(true),
            Ok(metadata) if !directory && metadata.file_type().is_file() => Ok(true),
            Ok(_) => Err("Invalid world cell file type".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.to_string()),
        };
        let inline = exists(&self.path(cell), false)?;
        let bundle = exists(&self.bundle_path(cell), true)?;
        if inline && bundle {
            return Err("Ambiguous world cell storage".into());
        }
        Ok(bundle)
    }

    pub fn load_index(&self) -> Result<WorldPartition, String> {
        let file =
            std::fs::File::open(self.root.join("world.gana-index")).map_err(|e| e.to_string())?;
        WorldPartition::read_from(BufReader::new(file))
    }

    pub fn save_index(&self, index: &WorldPartition) -> Result<(), String> {
        scene_io::save_with(&self.root.join("world.gana-index"), |file| {
            let mut writer = BufWriter::new(file);
            index.write_to(&mut writer)?;
            writer.flush()
        })
    }

    pub fn load_catalog(&self) -> Result<WorldCellCatalog, String> {
        let file =
            std::fs::File::open(self.root.join("world.gana-catalog")).map_err(|e| e.to_string())?;
        WorldCellCatalog::read_from(BufReader::new(file))
    }

    pub fn save_catalog(&self, catalog: &WorldCellCatalog) -> Result<(), String> {
        scene_io::save_with(&self.root.join("world.gana-catalog"), |file| {
            let mut writer = BufWriter::new(file);
            catalog.write_to(&mut writer)?;
            writer.flush()
        })
    }

    pub fn load(&self, cell: CellCoord) -> Result<Scene, String> {
        self.load_with_size(cell).map(|(scene, _)| scene)
    }

    /// Open a stable terrain-reference snapshot without decoding the cell scene.
    /// Inline cells have no separately addressable terrain documents.
    pub fn terrain_reader(
        &self,
        cell: CellCoord,
    ) -> Result<Option<scene_io::BundleTerrainReader>, String> {
        self.terrain_reader_cancellable(cell, &|| false)
    }

    pub(crate) fn terrain_reader_cancellable(
        &self,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<scene_io::BundleTerrainReader>, String> {
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        if self.is_bundle(cell)? {
            scene_io::BundleTerrainReader::open_cancellable(&self.bundle_path(cell), cancelled)
                .map(Some)
        } else {
            std::fs::metadata(self.path(cell)).map_err(|e| e.to_string())?;
            Ok(None)
        }
    }

    /// Open a document-residency session for a bundled cell. Inline cells
    /// have no separately addressable terrain documents.
    pub fn terrain_residency(
        &self,
        cell: CellCoord,
        serialized_budget: u64,
    ) -> Result<Option<crate::BundleTerrainResidency>, String> {
        self.terrain_reader(cell)?
            .map(|reader| crate::BundleTerrainResidency::new(reader, serialized_budget))
            .transpose()
    }

    /// Open a budgeted scene staging session for a bundled cell.
    pub fn bundle_load(
        &self,
        cell: CellCoord,
    ) -> Result<Option<scene_io::BundleSceneLoad>, String> {
        self.bundle_load_cancellable(cell, &|| false)
    }

    pub(crate) fn bundle_load_cancellable(
        &self,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<scene_io::BundleSceneLoad>, String> {
        if self.is_bundle(cell)? {
            scene_io::BundleSceneLoad::open_cancellable(&self.bundle_path(cell), cancelled)
                .map(Some)
        } else {
            std::fs::metadata(self.path(cell)).map_err(|e| e.to_string())?;
            Ok(None)
        }
    }

    /// Open a bundled cell and reuse matching resident terrain revisions.
    /// A stale or unrelated residency snapshot is rejected before staging.
    /// Inline cells return None, as with bundle_load.
    pub fn bundle_load_reusing(
        &self,
        cell: CellCoord,
        residency: &crate::BundleTerrainResidency,
    ) -> Result<Option<scene_io::BundleSceneLoad>, String> {
        self.bundle_load_reusing_cancellable(cell, residency, &|| false)
    }

    pub(crate) fn bundle_load_reusing_cancellable(
        &self,
        cell: CellCoord,
        residency: &crate::BundleTerrainResidency,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<scene_io::BundleSceneLoad>, String> {
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        if !self.is_bundle(cell)? {
            std::fs::metadata(self.path(cell)).map_err(|e| e.to_string())?;
            return Ok(None);
        }
        let mut load =
            scene_io::BundleSceneLoad::open_cancellable(&self.bundle_path(cell), cancelled)?;
        residency.stage_residents(&mut load)?;
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        Ok(Some(load))
    }

    /// The size of the serialized file, not the decoded scene's heap usage.
    pub fn serialized_size(&self, cell: CellCoord) -> Result<u64, String> {
        if self.is_bundle(cell)? {
            return scene_io::bundle_serialized_size(&self.bundle_path(cell));
        }
        Ok(std::fs::metadata(self.path(cell))
            .map_err(|e| e.to_string())?
            .len())
    }

    /// Read the actual bytes so a changed file cannot bypass a caller's budget.
    pub fn load_with_size(&self, cell: CellCoord) -> Result<(Scene, u64), String> {
        if self.is_bundle(cell)? {
            return scene_io::load_bundle_with_size(&self.bundle_path(cell));
        }
        self.load_inline_with_size(cell, &|| false)
    }

    fn load_inline_with_size(
        &self,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Scene, u64), String> {
        let text = scene_io::read_scene_text_cancellable(&self.path(cell), cancelled)?;
        let scene = scene_io::decode(&text)?;
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        Ok((scene, text.len() as u64))
    }

    /// Check cancellation between terrain documents. An in-progress file read
    /// or final scene validation cannot be interrupted.
    pub(crate) fn load_with_size_cancellable(
        &self,
        cell: CellCoord,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Scene, u64), String> {
        if cancelled() {
            return Err("World cell load cancelled".into());
        }
        if self.is_bundle(cell)? {
            let mut load =
                scene_io::BundleSceneLoad::open_cancellable(&self.bundle_path(cell), cancelled)?;
            loop {
                if cancelled() {
                    return Err("World cell load cancelled".into());
                }
                let step = load.step_cancellable(1, u64::MAX, cancelled)?;
                if step.remaining == 0 {
                    break;
                }
            }
            if cancelled() {
                return Err("World cell load cancelled".into());
            }
            let result = load.finish_with_size()?;
            if cancelled() {
                return Err("World cell load cancelled".into());
            }
            Ok(result)
        } else {
            self.load_inline_with_size(cell, cancelled)
        }
    }

    /// Replace the cell file atomically after validating the scene.
    pub fn save(&self, cell: CellCoord, scene: &Scene) -> Result<(), String> {
        if self.is_bundle(cell)? {
            return scene_io::update_bundle(&self.bundle_path(cell), scene);
        }
        scene_io::save(&self.path(cell), scene)
    }

    /// Create a new cell bundle without replacing an existing cell.
    pub fn save_bundle_new(&self, cell: CellCoord, scene: &Scene) -> Result<(), String> {
        if self.is_bundle(cell)? || self.path(cell).exists() {
            return Err("World cell already exists".into());
        }
        scene_io::save_bundle(&self.bundle_path(cell), scene)
    }

    pub fn loader(self, capacity: usize) -> Result<WorldLoader<Scene>, String> {
        WorldLoader::new_cancellable(capacity, move |request, cancelled| {
            self.load_with_size_cancellable(request.cell, cancelled)
                .map(|(scene, _)| scene)
        })
    }

    /// Load cells on the world worker with a shared serialized terrain cache.
    /// The cache budget excludes decoded scenes returned to the caller.
    pub fn loader_with_terrain_cache(
        self,
        capacity: usize,
        terrain_bytes: u64,
    ) -> Result<WorldLoader<Scene>, String> {
        let mut cache = crate::WorldTerrainCache::new(terrain_bytes)?;
        WorldLoader::new_cancellable(capacity, move |request, cancelled| {
            cache
                .load(&self, request.cell, cancelled)
                .map(|(scene, _)| scene)
        })
    }
}

/// A world bundle has one global scene, a catalog and one scene file per owned cell.
pub struct WorldBundle {
    pub store: WorldCellStore,
    pub catalog: WorldCellCatalog,
    pub global: Scene,
}

/// Serialized size and validation outcome for one proposed world cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldExportCellPlan {
    pub cell: CellCoord,
    pub bundled: bool,
    pub objects: usize,
    pub bytes: Result<usize, String>,
}

/// A read-only export estimate. Sizes exclude filesystem overhead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldExportPlan {
    pub global_bytes: usize,
    pub catalog_bytes: usize,
    pub graph_index_bytes: usize,
    pub cells: Vec<WorldExportCellPlan>,
}

impl WorldExportPlan {
    /// Return None if a cell cannot be encoded or the total overflows.
    pub fn total_bytes(&self) -> Option<usize> {
        self.cells.iter().try_fold(
            self.global_bytes
                .checked_add(self.catalog_bytes)?
                .checked_add(self.graph_index_bytes)?,
            |total, cell| total.checked_add(*cell.bytes.as_ref().ok()?),
        )
    }

    /// Reject unencodable cells and cells larger than the requested limit.
    pub fn check_cell_budget(&self, max_bytes: usize) -> Result<(), String> {
        if max_bytes == 0 {
            return Err("World cell byte budget must be positive".into());
        }
        for cell in &self.cells {
            let bytes = cell
                .bytes
                .as_ref()
                .map_err(|error| format!("Cell ({}, {}): {error}", cell.cell.x, cell.cell.z))?;
            if *bytes > max_bytes {
                return Err(format!(
                    "Cell ({}, {}) requires {bytes} bytes, exceeding the {max_bytes} byte budget",
                    cell.cell.x, cell.cell.z
                ));
            }
        }
        Ok(())
    }
}

/// Graph references and their owning cells, exported with the world.
pub type WorldGraphObjects = std::collections::BTreeMap<u64, CellCoord>;

impl WorldBundle {
    /// Read the bounded graph reference index and verify it matches the graph.
    pub fn load_graph_objects(
        root: &Path,
        catalog: &WorldCellCatalog,
        graph: &crate::Graph,
    ) -> Result<WorldGraphObjects, String> {
        let refs = graph.object_references();
        if refs.is_empty() {
            return Ok(WorldGraphObjects::new());
        }
        let file = std::fs::File::open(root.join("world.gana-graph-objects"))
            .map_err(|e| format!("Re-export the world to index graph objects: {e}"))?;
        let mut text = String::new();
        file.take(65537)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        if text.len() > 65536 {
            return Err("World graph object index exceeds the size limit".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-world-graph-objects 1") {
            return Err("Unsupported world graph object index".into());
        }
        let mut objects = WorldGraphObjects::new();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["object", id, x, z] = fields.as_slice() else {
                return Err("Invalid world graph object record".into());
            };
            let id = id.parse::<u64>().map_err(|_| "Invalid graph object ID")?;
            let cell = CellCoord {
                x: x.parse().map_err(|_| "Invalid graph object cell")?,
                z: z.parse().map_err(|_| "Invalid graph object cell")?,
            };
            if !refs.contains(&id)
                || catalog.coverage(cell).is_none()
                || objects.insert(id, cell).is_some()
            {
                return Err("Invalid or duplicate world graph object".into());
            }
        }
        if objects.len() != refs.len() {
            return Err("World graph object index is incomplete".into());
        }
        Ok(objects)
    }

    fn graph_object_index(
        scene: &Scene,
        split: &WorldSceneCells,
    ) -> Result<Option<String>, String> {
        let Some(text) = &scene.visual_graph else {
            return Ok(None);
        };
        let graph = crate::Graph::decode(text)?;
        graph.validate_scene_objects(scene)?;
        let refs = graph.object_references();
        if refs.is_empty() {
            return Ok(None);
        }
        let owners: std::collections::HashMap<_, _> = split
            .cells
            .iter()
            .flat_map(|(&cell, scene)| scene.objects.iter().map(move |object| (object.id, cell)))
            .collect();
        let mut output = String::from("gana-world-graph-objects 1\n");
        for id in refs {
            let cell = owners.get(&id).ok_or("Missing graph object owner")?;
            use std::fmt::Write;
            writeln!(&mut output, "object {id} {} {}", cell.x, cell.z)
                .map_err(|e| e.to_string())?;
        }
        Ok(Some(output))
    }

    /// Partition and validate serialization without creating a directory.
    pub fn plan_export(
        scene: &Scene,
        cell_size: f64,
        terrain_bundles: bool,
    ) -> Result<WorldExportPlan, String> {
        Self::plan_export_storage(scene, cell_size, terrain_bundles, false)
    }

    /// Plan bundles for cells containing meshes or terrain.
    pub fn plan_asset_bundle_export(
        scene: &Scene,
        cell_size: f64,
    ) -> Result<WorldExportPlan, String> {
        Self::plan_export_storage(scene, cell_size, true, true)
    }

    fn plan_export_storage(
        scene: &Scene,
        cell_size: f64,
        terrain_bundles: bool,
        mesh_bundles: bool,
    ) -> Result<WorldExportPlan, String> {
        let split = WorldSceneCells::split(scene, cell_size)?;
        let global_bytes = scene_io::encode(&split.global)?.len();
        let catalog_bytes = split.catalog()?.encode()?.len();
        let graph_index_bytes =
            Self::graph_object_index(scene, &split)?.map_or(0, |text| text.len());
        let cells = split
            .cells
            .iter()
            .map(|(&cell, scene)| {
                let bundled = (terrain_bundles && !scene.terrains.is_empty())
                    || (mesh_bundles && !scene.assets.is_empty());
                let bytes = if bundled {
                    scene_io::bundle_encoded_size(scene).and_then(|size| {
                        size.manifest_bytes
                            .checked_add(size.terrain_bytes)
                            .and_then(|n| n.checked_add(size.mesh_bytes))
                            .ok_or("Bundle size overflow".into())
                    })
                } else {
                    scene_io::encode(scene).map(|text| text.len())
                };
                WorldExportCellPlan {
                    cell,
                    bundled,
                    objects: scene.objects.len(),
                    bytes,
                }
            })
            .collect();
        Ok(WorldExportPlan {
            global_bytes,
            catalog_bytes,
            graph_index_bytes,
            cells,
        })
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let store = WorldCellStore::open(root)?;
        let catalog = store.load_catalog()?;
        let global = scene_io::load_scene(&store.root.join("global.gana"))?;
        if !global.objects.is_empty()
            || !global.box_colliders.is_empty()
            || !global.box_distance_limits.is_empty()
            || !global.prefab_links.is_empty()
            || !global.terrains.is_empty()
            || !global.lod_chains.is_empty()
            || !global.asset_sources.is_empty()
        {
            return Err("World global scene contains cell data".into());
        }
        global.validate_vegetation_bindings()?;
        if global.assets.iter().any(|asset| {
            !global
                .vegetation_mesh_bindings
                .iter()
                .any(|b| b.mesh == asset.id)
        }) {
            return Err("World global scene contains unbound mesh assets".into());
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
        Self::export_new_with_storage(root, scene, cell_size, false, false)
    }

    /// Export terrain-bearing cells as bundles. Other cells retain inline storage.
    pub fn export_new_with_terrain_bundles(
        root: impl AsRef<Path>,
        scene: &Scene,
        cell_size: f64,
    ) -> Result<Self, String> {
        Self::export_new_with_storage(root, scene, cell_size, true, false)
    }

    /// Externalize mesh and terrain documents in each applicable cell.
    pub fn export_new_with_asset_bundles(
        root: impl AsRef<Path>,
        scene: &Scene,
        cell_size: f64,
    ) -> Result<Self, String> {
        Self::export_new_with_storage(root, scene, cell_size, true, true)
    }

    fn export_new_with_storage(
        root: impl AsRef<Path>,
        scene: &Scene,
        cell_size: f64,
        terrain_bundles: bool,
        mesh_bundles: bool,
    ) -> Result<Self, String> {
        let split = WorldSceneCells::split(scene, cell_size)?;
        let catalog = split.catalog()?;
        let graph_objects = Self::graph_object_index(scene, &split)?;
        std::fs::create_dir(root.as_ref())
            .map_err(|e| format!("Could not create new world directory: {e}"))?;
        let store = WorldCellStore::open(root.as_ref())?;
        let write = || -> Result<(), String> {
            scene_io::save(&store.root.join("global.gana"), &split.global)?;
            for (&cell, scene) in &split.cells {
                if (terrain_bundles && !scene.terrains.is_empty())
                    || (mesh_bundles && !scene.assets.is_empty())
                {
                    store.save_bundle_new(cell, scene)?;
                } else {
                    store.save(cell, scene)?;
                }
            }
            if let Some(index) = &graph_objects {
                scene_io::save_text(&store.root.join("world.gana-graph-objects"), index)?;
            }
            store.save_catalog(&catalog)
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
    fn store_reads_index_and_catalog_beyond_legacy_byte_ceiling() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-world-index-{}-{nonce}", std::process::id()));
        let store = WorldCellStore::create(&root).unwrap();
        let padding = " ".repeat(gana_core::MAX_WORLD_INDEX_BYTES + 1);
        std::fs::write(
            root.join("world.gana-index"),
            format!("gana-world-index 1\ncell-size 1\nitem {padding}1 0 0 1 1\n"),
        )
        .unwrap();
        std::fs::write(
            root.join("world.gana-catalog"),
            format!("gana-world-catalog 2\ncell-size 1\ncell {padding}0 0 0 0 1 1\n"),
        )
        .unwrap();
        assert!(store.load_index().unwrap().bounds(1).is_some());
        assert_eq!(
            store.load_catalog().unwrap().near([0., 0.], 0.).unwrap(),
            vec![CellCoord { x: 0, z: 0 }]
        );
        std::fs::remove_file(root.join("world.gana-index")).unwrap();
        std::fs::remove_file(root.join("world.gana-catalog")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn streaming_index_and_catalog_save_round_trip() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-world-stream-codec-{}-{nonce}",
            std::process::id()
        ));
        let store = WorldCellStore::create(&root).unwrap();
        let bounds = PartitionBounds::new([-10000., -10000.], [10000., 10000.]).unwrap();
        let mut index = WorldPartition::new(1.).unwrap();
        index.insert(42, bounds).unwrap();
        let catalog =
            WorldCellCatalog::new(1., [(CellCoord { x: 0, z: 0 }, bounds)].into()).unwrap();
        store.save_index(&index).unwrap();
        store.save_catalog(&catalog).unwrap();
        let index_path = root.join("world.gana-index");
        let original = std::fs::read(&index_path).unwrap();
        let failure = scene_io::save_with(&index_path, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("interrupted"))
        });
        assert!(failure.is_err());
        assert_eq!(std::fs::read(&index_path).unwrap(), original);
        assert_eq!(store.load_index().unwrap(), index);
        assert_eq!(store.load_catalog().unwrap(), catalog);
        std::fs::remove_file(root.join("world.gana-index")).unwrap();
        std::fs::remove_file(root.join("world.gana-catalog")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn asset_bundle_world_streams_shared_mesh_revisions() {
        use crate::{StreamedWorld, WorldMeshCacheBudget, WorldStreamOptions};
        use gana_core::{
            Material, MaterialTextureChannel, Mesh, MeshAsset, SceneObject, Transform,
            VirtualTextureBinding,
        };
        let root =
            std::env::temp_dir().join(format!("gana-world-mesh-stream-{}", std::process::id()));
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(
                MeshAsset::new(
                    "Triangle".into(),
                    Mesh::new(
                        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                        vec![[0, 1, 2]],
                    )
                    .and_then(|mesh| mesh.with_materials(vec![Material::default()], vec![0]))
                    .unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "textures/triangle.gvt".into(),
            })
            .unwrap();
        for (id, x) in [(1, 1.), (2, 21.)] {
            let transform = Transform {
                position: [x, 0., 1.],
                ..Transform::default()
            };
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Triangle".into(),
                transform,
            });
        }
        let plan = WorldBundle::plan_asset_bundle_export(&scene, 10.).unwrap();
        assert!(plan.cells.iter().all(|c| c.bundled));
        let bundle = WorldBundle::export_new_with_asset_bundles(&root, &scene, 10.).unwrap();
        let config = StreamConfig {
            load_distance: 2.,
            unload_distance: 3.,
            max_resident: 2,
            max_in_flight: 1,
        };
        let options = WorldStreamOptions {
            terrain_cache_bytes: Some(1_000_000),
            ..Default::default()
        };
        let budget = WorldMeshCacheBudget {
            serialized_bytes: 1_000_000,
            estimated_bytes: 1_000_000,
        };
        let mut world =
            StreamedWorld::with_asset_caches(bundle, config, options, None, budget).unwrap();
        for (position, cell) in [
            ([1., 1.], CellCoord { x: 0, z: 0 }),
            ([21., 1.], CellCoord { x: 2, z: 0 }),
        ] {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = world.update(position).unwrap();
                assert!(update.failed.is_empty());
                if world.cells().contains_key(&cell) {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert_eq!(
                world.snapshot().unwrap().virtual_texture_bindings,
                scene.virtual_texture_bindings
            );
        }
        let stats = world.mesh_cache_stats().unwrap();
        assert_eq!(stats.documents_read, 1);
        assert_eq!(stats.reused_documents, 1);
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn terrain_cell_bundles_stream_with_actual_serialized_budgets() {
        use crate::StreamedWorld;
        use gana_core::{HeightField, SceneObject, TerrainAsset, Transform};
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-world-terrain-bundle-{}-{nonce}",
            std::process::id()
        ));
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let mesh = field.to_mesh().unwrap().content_id();
        let mut scene = Scene::default();
        scene
            .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ground".into(),
            transform: Transform {
                position: [1., 0., 1.],
                ..Default::default()
            },
        });
        let bundle = WorldBundle::export_new_with_terrain_bundles(&root, &scene, 10.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let size = bundle.store.serialized_size(cell).unwrap();
        let reader = bundle.store.terrain_reader(cell).unwrap().unwrap();
        assert_eq!(reader.load(mesh).unwrap(), scene.terrains[0]);
        let mut residency = bundle
            .store
            .terrain_residency(cell, u64::MAX)
            .unwrap()
            .unwrap();
        residency.request(&[mesh]).unwrap();
        residency.step(1, u64::MAX).unwrap();
        assert_eq!(residency.get(mesh).unwrap(), &scene.terrains[0]);
        let mut staged = bundle
            .store
            .bundle_load_reusing(cell, &residency)
            .unwrap()
            .unwrap();
        assert_eq!(staged.step(1, 1).unwrap().documents_read, 0);
        assert_eq!(staged.finish().unwrap(), bundle.store.load(cell).unwrap());
        assert!(bundle
            .store
            .terrain_reader(CellCoord { x: 100, z: 100 })
            .is_err());
        let (loaded, actual) = bundle.store.load_with_size(cell).unwrap();
        assert_eq!(size, actual);
        assert_eq!(
            bundle
                .store
                .load_with_size_cancellable(cell, &|| false)
                .unwrap(),
            (loaded.clone(), actual)
        );
        assert!(bundle
            .store
            .load_with_size_cancellable(cell, &|| true)
            .is_err());
        let checks = std::cell::Cell::new(0);
        assert!(bundle
            .store
            .load_with_size_cancellable(cell, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .is_err());
        assert_eq!(loaded.objects, scene.objects);
        assert_eq!(loaded.terrains, scene.terrains);
        bundle.store.save(cell, &loaded).unwrap();
        assert_eq!(bundle.store.load(cell).unwrap(), loaded);
        assert_eq!(bundle.store.serialized_size(cell).unwrap(), size);
        assert!(bundle.store.save_bundle_new(cell, &loaded).is_err());
        let config = StreamConfig {
            load_distance: 20.,
            unload_distance: 30.,
            max_resident: 1,
            max_in_flight: 1,
        };
        let mut small = StreamedWorld::with_byte_budget(bundle, config, size - 1).unwrap();
        small.update([1., 1.]).unwrap();
        assert_eq!(
            small.budget_exclusion_details()[&cell].serialized_required,
            Some(size)
        );
        small.shutdown().unwrap();
        let mut world =
            StreamedWorld::with_byte_budget(WorldBundle::open(&root).unwrap(), config, size)
                .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = world.update([1., 1.]).unwrap();
            assert!(update.failed.is_empty());
            if world.cells().contains_key(&cell) {
                assert_eq!(world.resident_serialized_bytes(), size);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.shutdown().unwrap();
        let mut cached =
            StreamedWorld::with_terrain_cache(WorldBundle::open(&root).unwrap(), config, size)
                .unwrap();
        for _ in 0..2 {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let update = cached.update([1., 1.]).unwrap();
                assert!(update.failed.is_empty());
                if cached.cells().contains_key(&cell) {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            cached.update([1000., 1000.]).unwrap();
            assert!(!cached.cells().contains_key(&cell));
        }
        assert!(cached.set_terrain_cache_budget(0).is_err());
        cached.set_terrain_cache_budget(1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cached.cells().contains_key(&cell) {
            assert!(cached.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(cached.terrain_cache_stats().unwrap().resident_cells, 0);
        assert_eq!(cached.terrain_cache_stats().unwrap().budget_bytes, 1);
        cached.update([1000., 1000.]).unwrap();
        cached.set_terrain_cache_budget(size).unwrap();
        while !cached.cells().contains_key(&cell) {
            assert!(cached.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(cached.terrain_cache_stats().unwrap().resident_cells, 1);
        assert_eq!(cached.terrain_cache_stats().unwrap().budget_bytes, size);
        assert!(cached.set_terrain_field_budget(Some(0)).is_err());
        cached.set_terrain_field_budget(Some(1)).unwrap();
        cached.update([1000., 1000.]).unwrap();
        while !cached.cells().contains_key(&cell) {
            assert!(cached.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let stats = cached.terrain_cache_stats().unwrap();
        assert_eq!(stats.field_budget_bytes, Some(1));
        assert_eq!(stats.resident_cells, 0);
        cached.set_terrain_field_budget(None).unwrap();
        cached.update([1000., 1000.]).unwrap();
        while !cached.cells().contains_key(&cell) {
            assert!(cached.update([1., 1.]).unwrap().failed.is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(cached.terrain_cache_stats().unwrap().resident_cells, 1);
        cached.shutdown().unwrap();
        let options = crate::WorldStreamOptions {
            serialized_cell_bytes: Some(size),
            estimated_cell_bytes: Some(u64::MAX),
            terrain_cache_bytes: Some(size),
        };
        assert!(StreamedWorld::with_options(
            WorldBundle::open(&root).unwrap(),
            config,
            crate::WorldStreamOptions {
                terrain_cache_bytes: Some(0),
                ..options
            },
            None,
        )
        .is_err());
        let mut combined = StreamedWorld::with_options(
            WorldBundle::open(&root).unwrap(),
            config,
            options,
            Some(crate::WorldChanges::default()),
        )
        .unwrap();
        combined
            .replace_changes(crate::WorldChanges::default())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = combined.update([1., 1.]).unwrap();
            assert!(update.failed.is_empty());
            if combined.cells().contains_key(&cell) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(combined.terrain_cache_stats().unwrap().documents_read, 1);
        combined.update([1000., 1000.]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let update = combined.update([1., 1.]).unwrap();
            assert!(update.failed.is_empty());
            if combined.cells().contains_key(&cell) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(combined.terrain_cache_stats().unwrap().reused_documents, 1);
        combined.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "large terrain world-cell stress test"]
    fn terrain_world_cell_exceeds_inline_cap_and_streams() {
        use crate::StreamedWorld;
        use gana_core::{HeightField, SceneObject, TerrainAsset, Transform};
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-large-world-cell-{}-{nonce}",
            std::process::id()
        ));
        let mut scene = Scene::default();
        for height in 0..17 {
            let mut field = HeightField::flat(9, 9, 1., height as f32).unwrap();
            for layer in 0..4 {
                let pixels = [20 + layer as u8, 80, 30, 255].repeat(256 * 256);
                field
                    .set_layer_texture(
                        layer,
                        Some(gana_core::Texture::new(256, 256, pixels).unwrap()),
                    )
                    .unwrap();
            }
            let mesh = field.to_mesh().unwrap().content_id();
            scene
                .add_terrain_asset("Ground".into(), TerrainAsset { mesh, field })
                .unwrap();
            scene.objects.push(SceneObject {
                id: height + 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Ground".into(),
                transform: Transform {
                    position: [1., 0., 1.],
                    ..Default::default()
                },
            });
        }
        assert!(scene_io::encode(&scene).is_err());
        let inline_plan = WorldBundle::plan_export(&scene, 100., false).unwrap();
        assert!(inline_plan.cells[0].bytes.is_err());
        assert!(inline_plan.total_bytes().is_none());
        let bundle_plan = WorldBundle::plan_export(&scene, 100., true).unwrap();
        assert!(bundle_plan.cells[0].bundled);
        assert!(bundle_plan.total_bytes().is_some());
        let bundle = WorldBundle::export_new_with_terrain_bundles(&root, &scene, 100.).unwrap();
        let cell = CellCoord { x: 0, z: 0 };
        let size = bundle.store.serialized_size(cell).unwrap();
        assert!(size > scene_io::LEGACY_INLINE_SCENE_BYTES as u64);
        let config = StreamConfig {
            load_distance: 20.,
            unload_distance: 30.,
            max_resident: 1,
            max_in_flight: 1,
        };
        let mut world = StreamedWorld::with_byte_budget(bundle, config, size).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let update = world.update([1., 1.]).unwrap();
            assert!(update.failed.is_empty(), "{:?}", update.failed);
            if let Some(loaded) = world.cells().get(&cell) {
                assert_eq!(loaded.objects, scene.objects);
                assert_eq!(loaded.terrains.len(), 17);
                assert_eq!(world.resident_serialized_bytes(), size);
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        world.shutdown().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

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
        assert!(store.terrain_residency(cell, 1024).unwrap().is_none());
        assert_eq!(
            store.load_with_size_cancellable(cell, &|| false).unwrap().0,
            scene
        );
        let checks = std::cell::Cell::new(0);
        assert!(store
            .load_with_size_cancellable(cell, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 3
            })
            .is_err());
        // Cancellation can arrive while the non-interruptible decoder runs.
        checks.set(0);
        assert_eq!(
            store.load_with_size_cancellable(cell, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 4
            }),
            Err("World cell load cancelled".into())
        );
        assert_eq!(checks.get(), 4);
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
