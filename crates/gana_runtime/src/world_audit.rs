//! Read-only validation of exported world cells, one scene at a time.
use crate::WorldBundle;
use gana_core::{
    AssetSource, CellCoord, LodChain, MeshAsset, SceneAudioClip, TerrainAsset, WorldSceneCells,
};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldCellAudit {
    pub cell: CellCoord,
    pub serialized_bytes: Option<u64>,
    pub objects: Option<usize>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldAudit {
    pub cells: Vec<WorldCellAudit>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WorldAuditOptions {
    pub max_cell_bytes: Option<u64>,
    /// Retains one copy of each unique shared resource for exact comparisons.
    pub check_shared_resources: bool,
}

#[derive(Default)]
struct SharedResources {
    meshes: HashMap<u64, (CellCoord, MeshAsset)>,
    sources: HashMap<u64, (CellCoord, AssetSource)>,
    lods: HashMap<u64, (CellCoord, LodChain)>,
    terrains: HashMap<u64, (CellCoord, TerrainAsset)>,
    audio: HashMap<u64, (CellCoord, SceneAudioClip)>,
}

fn compare_resources<T: Clone + PartialEq>(
    known: &mut HashMap<u64, (CellCoord, T)>,
    values: &[T],
    key: impl Fn(&T) -> u64,
    cell: CellCoord,
    kind: &str,
    errors: &mut Vec<String>,
) {
    for value in values {
        let id = key(value);
        if let Some((previous, existing)) = known.get(&id) {
            if existing != value {
                errors.push(format!(
                    "Conflicting {kind} {id} in cell ({}, {})",
                    previous.x, previous.z
                ));
            }
        } else {
            known.insert(id, (cell, value.clone()));
        }
    }
}

impl SharedResources {
    fn check(&mut self, scene: &gana_core::Scene, cell: CellCoord, errors: &mut Vec<String>) {
        compare_resources(
            &mut self.meshes,
            &scene.assets,
            |v| v.id,
            cell,
            "mesh",
            errors,
        );
        compare_resources(
            &mut self.sources,
            &scene.asset_sources,
            |v| v.mesh,
            cell,
            "source",
            errors,
        );
        compare_resources(
            &mut self.lods,
            &scene.lod_chains,
            |v| v.base,
            cell,
            "LOD chain",
            errors,
        );
        compare_resources(
            &mut self.terrains,
            &scene.terrains,
            |v| v.mesh,
            cell,
            "terrain",
            errors,
        );
        compare_resources(
            &mut self.audio,
            &scene.audio_clips,
            |v| v.id,
            cell,
            "audio clip",
            errors,
        );
    }
}

impl WorldAudit {
    pub fn is_valid(&self) -> bool {
        self.cells.iter().all(|cell| cell.errors.is_empty())
    }
}

impl WorldBundle {
    /// Decode cells individually and check ownership, coverage and object IDs.
    /// Shared resource equality and runtime behavior require separate checks.
    pub fn audit(&self, max_cell_bytes: Option<u64>) -> Result<WorldAudit, String> {
        self.audit_with_options(WorldAuditOptions {
            max_cell_bytes,
            ..Default::default()
        })
    }

    /// Optionally retain unique shared resources to compare their complete values.
    pub fn audit_with_options(&self, options: WorldAuditOptions) -> Result<WorldAudit, String> {
        if options.max_cell_bytes == Some(0) {
            return Err("World cell byte budget must be positive".into());
        }
        let mut owners = HashMap::new();
        let mut shared = options
            .check_shared_resources
            .then(SharedResources::default);
        let mut cells = Vec::new();
        for cell in self.catalog.cells() {
            let mut entry = WorldCellAudit {
                cell,
                serialized_bytes: None,
                objects: None,
                errors: Vec::new(),
            };
            match self.store.load_with_size(cell) {
                Err(error) => entry.errors.push(error),
                Ok((scene, bytes)) => {
                    entry.serialized_bytes = Some(bytes);
                    entry.objects = Some(scene.objects.len());
                    if options.max_cell_bytes.is_some_and(|limit| bytes > limit) {
                        entry
                            .errors
                            .push("Cell exceeds serialized-byte budget".into());
                    }
                    if scene.continuous_box_collisions
                        || !scene.point_lights.is_empty()
                        || !scene.spot_lights.is_empty()
                        || scene.localization_catalog.is_some()
                        || scene.cinematic_timeline.is_some()
                        || scene.visual_graph.is_some()
                        || scene.visual_ui.is_some()
                    {
                        entry.errors.push("Cell contains global data".into());
                    }
                    match WorldSceneCells::coverage_in_cell(&scene, self.catalog.cell_size(), cell)
                    {
                        Err(error) => entry.errors.push(error),
                        Ok(Some(bounds)) => {
                            let declared = self
                                .catalog
                                .coverage(cell)
                                .ok_or("Missing world coverage")?;
                            if (0..2).any(|axis| {
                                bounds.min[axis] < declared.min[axis]
                                    || bounds.max[axis] > declared.max[axis]
                            }) {
                                entry.errors.push("Cell exceeds catalog coverage".into());
                            }
                        }
                        Ok(None) => (),
                    }
                    for object in &scene.objects {
                        if let Some(previous) = owners.insert(object.id, cell) {
                            entry.errors.push(format!(
                                "Object {} also occurs in cell ({}, {})",
                                object.id, previous.x, previous.z
                            ));
                        }
                    }
                    if let Some(shared) = &mut shared {
                        shared.check(&scene, cell, &mut entry.errors);
                    }
                }
            }
            cells.push(entry);
        }
        Ok(WorldAudit { cells })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Scene, SceneObject, Transform};

    #[test]
    fn audit_detects_duplicate_ids_and_changed_coverage() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-world-audit-{}-{nonce}", std::process::id()));
        let scene = Scene {
            objects: [1., 11.]
                .into_iter()
                .enumerate()
                .map(|(i, x)| SceneObject {
                    id: i as u64 + 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Object".into(),
                    transform: Transform {
                        position: [x, 0., 1.],
                        ..Default::default()
                    },
                })
                .collect(),
            ..Default::default()
        };
        let world = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        assert!(world.audit(None).unwrap().is_valid());
        assert!(world.audit(Some(0)).is_err());
        let second = CellCoord { x: 1, z: 0 };
        let mut changed = world.store.load(second).unwrap();
        changed.objects[0].id = 1;
        changed.objects[0].transform.position[0] = 12.;
        world.store.save(second, &changed).unwrap();
        let audit = world.audit(None).unwrap();
        assert!(!audit.is_valid());
        let errors = &audit
            .cells
            .iter()
            .find(|c| c.cell == second)
            .unwrap()
            .errors;
        assert!(errors.iter().any(|e| e.contains("also occurs")));
        assert!(errors.iter().any(|e| e.contains("coverage")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn optional_shared_resource_checks_detect_conflicting_meshes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-world-shared-audit-{}-{nonce}",
            std::process::id()
        ));
        let mut scene = Scene::default();
        let mesh = gana_core::Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(gana_core::MeshAsset::new("Shared".into(), mesh).unwrap())
            .unwrap();
        for (i, x) in [1., 11.].into_iter().enumerate() {
            scene.objects.push(SceneObject {
                id: i as u64 + 1,
                parent: None,
                mesh: Some(id),
                material: None,
                name: "Object".into(),
                transform: Transform {
                    position: [x, 0., 1.],
                    ..Default::default()
                },
            });
        }
        let world = WorldBundle::export_new(&root, &scene, 10.).unwrap();
        let options = WorldAuditOptions {
            check_shared_resources: true,
            ..Default::default()
        };
        assert!(world.audit_with_options(options).unwrap().is_valid());
        let second = CellCoord { x: 1, z: 0 };
        let mut changed = world.store.load(second).unwrap();
        changed.assets[0].name = "Different name".into();
        world.store.save(second, &changed).unwrap();
        assert!(world.audit(None).unwrap().is_valid());
        let audit = world.audit_with_options(options).unwrap();
        assert!(!audit.is_valid());
        assert!(audit
            .cells
            .iter()
            .flat_map(|c| &c.errors)
            .any(|e| e.contains("Conflicting mesh")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
