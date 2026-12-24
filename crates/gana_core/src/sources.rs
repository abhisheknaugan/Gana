use crate::{MeshAsset, Scene};
use std::collections::HashSet;

/// Scene-local source identity. The mesh ID changes when the source is rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetSource {
    pub id: u64,
    pub mesh: u64,
    /// Original file path. Embedded meshes remain usable when this file is absent.
    pub path: String,
}

/// Scene references affected when a mesh is changed or removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MeshDependents {
    pub objects: Vec<u64>,
    pub lod_bases: Vec<u64>,
    pub sources: Vec<u64>,
}

impl Scene {
    /// Remove a mesh from this scene only when no scene content uses it.
    /// Its scene-local source registration is removed as well. The source file
    /// on disk is never modified. Callers must include references from separate
    /// documents such as HLOD in `protected_meshes` and checkpoint before removal.
    pub fn remove_unreferenced_mesh(
        &mut self,
        mesh: u64,
        protected_meshes: &[u64],
    ) -> Result<MeshAsset, String> {
        let index = self
            .assets
            .iter()
            .position(|a| a.id == mesh)
            .ok_or("Missing mesh asset")?;
        if protected_meshes.contains(&mesh)
            || self.objects.iter().any(|o| o.mesh == Some(mesh))
            || self.terrains.iter().any(|t| t.mesh == mesh)
            || self.vegetation_mesh_bindings.iter().any(|b| b.mesh == mesh)
            || self
                .lod_chains
                .iter()
                .any(|c| c.base == mesh || c.levels.iter().any(|l| l.mesh == mesh))
        {
            return Err("Mesh asset is still referenced".into());
        }
        self.asset_sources.retain(|s| s.mesh != mesh);
        Ok(self.assets.remove(index))
    }

    /// Include objects using a base mesh whose LOD chain references this mesh.
    pub fn mesh_dependents(&self, mesh: u64) -> Result<MeshDependents, String> {
        if self.asset(mesh).is_none() {
            return Err("Missing mesh asset".into());
        }
        self.validate_lod_chains()?;
        let mut bases: Vec<_> = self
            .lod_chains
            .iter()
            .filter(|c| c.levels.iter().any(|l| l.mesh == mesh))
            .map(|c| c.base)
            .collect();
        bases.sort_unstable();
        let mut objects: Vec<_> = self
            .objects
            .iter()
            .filter(|o| {
                o.mesh
                    .is_some_and(|id| id == mesh || bases.binary_search(&id).is_ok())
            })
            .map(|o| o.id)
            .collect();
        objects.sort_unstable();
        let mut sources: Vec<_> = self
            .asset_sources
            .iter()
            .filter(|s| s.mesh == mesh)
            .map(|s| s.id)
            .collect();
        sources.sort_unstable();
        Ok(MeshDependents {
            objects,
            lod_bases: bases,
            sources,
        })
    }

    pub(crate) fn validate_sources(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut meshes = HashSet::new();
        let mut paths = HashSet::new();
        let assets: HashSet<_> = self.assets.iter().map(|a| a.id).collect();
        for source in &self.asset_sources {
            if source.id == 0
                || !ids.insert(source.id)
                || !meshes.insert(source.mesh)
                || !assets.contains(&source.mesh)
                || !paths.insert(&source.path)
                || source.path.trim().is_empty()
                || source.path.len() > 4096
                || source.path.contains('\0')
            {
                return Err("Invalid or duplicate asset source".into());
            }
        }
        Ok(())
    }

    /// Register one source per mesh. Identical meshes share their existing source.
    pub fn register_source(&mut self, mesh: u64, path: String) -> Result<u64, String> {
        if path.trim().is_empty()
            || path.len() > 4096
            || path.contains('\0')
            || self.asset(mesh).is_none()
        {
            return Err("Invalid asset source".into());
        }
        if let Some(source) = self.asset_sources.iter().find(|s| s.path == path) {
            return if source.mesh == mesh {
                Ok(source.id)
            } else {
                Err("Source changed -- use Reimport source".into())
            };
        }
        if self.asset_sources.iter().any(|s| s.mesh == mesh) {
            return Err("Identical mesh already has a source -- place the existing asset".into());
        }
        let id = self
            .asset_sources
            .iter()
            .map(|s| s.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("No source IDs available")?;
        self.asset_sources.push(AssetSource { id, mesh, path });
        Ok(id)
    }

    /// Replace every instance of the source mesh in one validated operation.
    pub fn reimport_source(
        &mut self,
        source_id: u64,
        asset: MeshAsset,
        path: String,
    ) -> Result<(), String> {
        let mut next = self.clone();
        let index = next
            .asset_sources
            .iter()
            .position(|s| s.id == source_id)
            .ok_or("Missing asset source")?;
        let old = next.asset_sources[index].mesh;
        if next
            .asset_sources
            .iter()
            .any(|s| s.id != source_id && (s.path == path || s.mesh == asset.id))
        {
            return Err("Another source already owns this path or mesh".into());
        }
        let new = next.add_asset(asset)?;
        for object in &mut next.objects {
            if object.mesh == Some(old) {
                object.mesh = Some(new);
            }
        }
        next.asset_sources[index].mesh = new;
        next.asset_sources[index].path = path;
        if old != new {
            next.lod_chains
                .retain(|c| c.base != old && !c.levels.iter().any(|l| l.mesh == old));
            next.assets.retain(|a| a.id != old);
        }
        next.validate_assets()?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene_io, Mesh, SceneObject, Transform};

    fn triangle(size: f32) -> MeshAsset {
        MeshAsset::new(
            "Triangle".into(),
            Mesh::new(
                vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn removal_rejects_every_scene_reference_without_mutation() {
        let mut scene = Scene::default();
        let base = scene.add_asset(triangle(1.)).unwrap();
        let level = scene.add_asset(triangle(2.)).unwrap();
        scene.register_source(base, "base.glb".into()).unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(base),
            material: None,
            name: "Instance".into(),
            transform: Transform::default(),
        });
        let before = scene.clone();
        assert!(scene.remove_unreferenced_mesh(base, &[]).is_err());
        assert_eq!(scene, before);
        scene.objects.clear();
        scene.lod_chains.push(crate::LodChain {
            base,
            levels: vec![crate::LodLevel {
                mesh: level,
                min_distance: 10.,
            }],
        });
        let before = scene.clone();
        assert!(scene.remove_unreferenced_mesh(base, &[]).is_err());
        assert!(scene.remove_unreferenced_mesh(level, &[]).is_err());
        assert_eq!(scene, before);
        scene.lod_chains.clear();
        scene
            .vegetation_mesh_bindings
            .push(crate::VegetationMeshBinding {
                species: 1,
                mesh: base,
            });
        let before = scene.clone();
        assert!(scene.remove_unreferenced_mesh(base, &[]).is_err());
        assert_eq!(scene, before);
        scene.vegetation_mesh_bindings.clear();
        scene.terrains.push(crate::TerrainAsset {
            mesh: base,
            field: crate::HeightField::flat(2, 2, 1., 0.).unwrap(),
        });
        let before = scene.clone();
        assert!(scene.remove_unreferenced_mesh(base, &[]).is_err());
        assert_eq!(scene, before);
    }

    #[test]
    fn explicit_removal_clears_source_and_round_trips() {
        let mut scene = Scene::default();
        let removed = scene.add_asset(triangle(1.)).unwrap();
        let retained = scene.add_asset(triangle(2.)).unwrap();
        scene
            .register_source(removed, "removed.glb".into())
            .unwrap();
        scene
            .register_source(retained, "retained.glb".into())
            .unwrap();
        let before = scene.clone();
        assert!(scene.remove_unreferenced_mesh(removed, &[removed]).is_err());
        assert_eq!(scene, before);
        let asset = scene.remove_unreferenced_mesh(removed, &[]).unwrap();
        assert_eq!(asset.id, removed);
        assert!(scene.asset(removed).is_none());
        assert_eq!(scene.asset_sources.len(), 1);
        assert_eq!(scene.asset_sources[0].mesh, retained);
        assert!(scene.remove_unreferenced_mesh(removed, &[]).is_err());
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn dependency_report_includes_indirect_lod_instances() {
        let mut scene = Scene::default();
        let base = scene.add_asset(triangle(1.)).unwrap();
        let level = scene.add_asset(triangle(2.)).unwrap();
        let source = scene.register_source(level, "level.glb".into()).unwrap();
        scene
            .add_lod_chain(crate::LodChain {
                base,
                levels: vec![crate::LodLevel {
                    mesh: level,
                    min_distance: 10.,
                }],
            })
            .unwrap();
        for (id, mesh) in [(2, base), (1, level)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: id.to_string(),
                transform: Transform::default(),
            });
        }
        assert_eq!(
            scene.mesh_dependents(level).unwrap(),
            MeshDependents {
                objects: vec![1, 2],
                lod_bases: vec![base],
                sources: vec![source]
            }
        );
        assert!(scene.mesh_dependents(0).is_err());
    }

    #[test]
    fn source_round_trip_and_reimport_updates_all_instances() {
        let mut scene = Scene::default();
        let old = scene.add_asset(triangle(1.)).unwrap();
        let source = scene
            .register_source(old, "C:/models/茶.glb".into())
            .unwrap();
        for id in 1..=2 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(old),
                material: None,
                name: "Instance".into(),
                transform: Transform::default(),
            });
        }
        let mut scene = scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();
        let updated = triangle(2.);
        let new = updated.id;
        scene
            .reimport_source(source, updated, "C:/moved/茶.glb".into())
            .unwrap();
        assert!(scene.objects.iter().all(|o| o.mesh == Some(new)));
        assert!(scene.asset(old).is_none());
        assert_eq!(scene.asset_sources[0].id, source);
        assert_eq!(scene.asset_sources[0].path, "C:/moved/茶.glb");
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn invalid_reimport_is_atomic_and_sources_are_unique() {
        let mut scene = Scene::default();
        let a = scene.add_asset(triangle(1.)).unwrap();
        let b = scene.add_asset(triangle(2.)).unwrap();
        let source = scene.register_source(a, "a.glb".into()).unwrap();
        scene.register_source(b, "b.glb".into()).unwrap();
        let before = scene.clone();
        assert!(scene
            .reimport_source(source, triangle(2.), "a.glb".into())
            .is_err());
        assert_eq!(scene, before);
        assert!(scene.register_source(b, "a.glb".into()).is_err());
        assert!(scene
            .reimport_source(source, triangle(3.), "".into())
            .is_err());
        assert_eq!(scene, before);
        assert!(
            scene_io::decode("gana-scene 10\nlighting 1 0 0 1 0.2 1 medium\nsource 1 5 zz\n")
                .is_err()
        );
    }
}
