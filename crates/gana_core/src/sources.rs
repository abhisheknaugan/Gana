use crate::{MeshAsset, Scene};
use std::collections::{HashMap, HashSet};

/// Scene-local source identity. The mesh ID changes when the source is rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetSource {
    pub id: u64,
    pub mesh: u64,
    /// Original file path. Embedded meshes remain usable when this file is absent.
    pub path: String,
    /// A stable position within a sectioned static import.
    pub section: Option<SourceSection>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceSection {
    pub index: u32,
    pub count: u32,
}

/// Scene references affected when a mesh is changed or removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MeshDependents {
    pub objects: Vec<u64>,
    pub lod_bases: Vec<u64>,
    pub sources: Vec<u64>,
}

/// References known to the scene. Separate documents may also reference a mesh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MeshUsage {
    pub mesh: u64,
    pub objects: usize,
    pub terrain: bool,
    pub vegetation: bool,
    pub virtual_textures: bool,
    pub lod: bool,
    pub source: bool,
}

impl MeshUsage {
    /// Source registration alone does not place or otherwise use a mesh.
    pub fn is_scene_referenced(&self) -> bool {
        self.objects != 0 || self.terrain || self.vegetation || self.virtual_textures || self.lod
    }
}

impl Scene {
    /// Summarize scene-local mesh references in stable ID order. External
    /// documents such as HLOD are outside this query.
    pub fn mesh_usage(&self) -> Result<Vec<MeshUsage>, String> {
        let mut usage: HashMap<u64, MeshUsage> = self
            .assets
            .iter()
            .map(|asset| {
                (
                    asset.id,
                    MeshUsage {
                        mesh: asset.id,
                        ..Default::default()
                    },
                )
            })
            .collect();
        if usage.len() != self.assets.len() {
            return Err("Duplicate mesh asset".into());
        }
        fn reference(
            usage: &mut HashMap<u64, MeshUsage>,
            id: u64,
        ) -> Result<&mut MeshUsage, String> {
            usage
                .get_mut(&id)
                .ok_or_else(|| "Missing referenced mesh".into())
        }
        for object in &self.objects {
            if let Some(id) = object.mesh {
                reference(&mut usage, id)?.objects += 1;
            }
        }
        for terrain in &self.terrains {
            reference(&mut usage, terrain.mesh)?.terrain = true;
        }
        for binding in &self.vegetation_mesh_bindings {
            reference(&mut usage, binding.mesh)?.vegetation = true;
        }
        for binding in &self.virtual_texture_bindings {
            reference(&mut usage, binding.mesh)?.virtual_textures = true;
        }
        for chain in &self.lod_chains {
            reference(&mut usage, chain.base)?.lod = true;
            for level in &chain.levels {
                reference(&mut usage, level.mesh)?.lod = true;
            }
        }
        for source in &self.asset_sources {
            reference(&mut usage, source.mesh)?.source = true;
        }
        let mut result: Vec<_> = usage.into_values().collect();
        result.sort_unstable_by_key(|entry| entry.mesh);
        Ok(result)
    }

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
            || self.virtual_texture_bindings.iter().any(|b| b.mesh == mesh)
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
        let mut paths = HashMap::new();
        let mut sections = HashSet::new();
        let assets: HashSet<_> = self.assets.iter().map(|a| a.id).collect();
        for source in &self.asset_sources {
            if source.id == 0
                || !ids.insert(source.id)
                || !meshes.insert(source.mesh)
                || !assets.contains(&source.mesh)
                || source.path.trim().is_empty()
                || source.path.len() > 4096
                || source.path.contains('\0')
            {
                return Err("Invalid or duplicate asset source".into());
            }
            let kind = source.section.map(|section| section.count);
            if let Some(previous) = paths.insert(&source.path, kind) {
                if previous != kind || kind.is_none() {
                    return Err("Conflicting asset source paths".into());
                }
            }
            if let Some(section) = source.section {
                if section.count == 0
                    || section.count > 100_000
                    || section.index >= section.count
                    || !sections.insert((&source.path, section.index))
                {
                    return Err("Invalid or duplicate source section".into());
                }
            }
        }
        Ok(())
    }

    /// Register one source per mesh. Identical meshes share their existing source.
    pub fn register_source(&mut self, mesh: u64, path: String) -> Result<u64, String> {
        self.register_source_part(mesh, path, None)
    }

    pub fn register_source_part(
        &mut self,
        mesh: u64,
        path: String,
        section: Option<SourceSection>,
    ) -> Result<u64, String> {
        if path.trim().is_empty()
            || path.len() > 4096
            || path.contains('\0')
            || self.asset(mesh).is_none()
        {
            return Err("Invalid asset source".into());
        }
        if section.is_some_and(|s| s.count == 0 || s.count > 100_000 || s.index >= s.count) {
            return Err("Invalid source section".into());
        }
        if self
            .asset_sources
            .iter()
            .any(|s| s.path == path && s.section.map(|p| p.count) != section.map(|p| p.count))
        {
            return Err("Conflicting asset source paths".into());
        }
        if let Some(source) = self
            .asset_sources
            .iter()
            .find(|s| s.path == path && s.section == section)
        {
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
        self.asset_sources.push(AssetSource {
            id,
            mesh,
            path,
            section,
        });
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
        if next.asset_sources[index].section.is_some() {
            return Err("Reimport the complete source section group".into());
        }
        let old = next.asset_sources[index].mesh;
        if asset.id != old && next.terrains.iter().any(|terrain| terrain.mesh == old) {
            return Err("Cannot replace a generated terrain mesh through source reimport".into());
        }
        if asset.id != old && next.terrains.iter().any(|terrain| terrain.mesh == asset.id) {
            return Err("Cannot reimport a model as an existing generated terrain mesh".into());
        }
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
        for binding in &mut next.vegetation_mesh_bindings {
            if binding.mesh == old {
                binding.mesh = new;
            }
        }
        for binding in &mut next.virtual_texture_bindings {
            if binding.mesh == old {
                binding.mesh = new;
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
        next.validate_virtual_texture_bindings()?;
        next.validate_vegetation_bindings()?;
        next.validate_terrains()?;
        next.validate_mesh_ray_colliders()?;
        next.validate_box_colliders()?;
        *self = next;
        Ok(())
    }

    /// Replace all available sections of a source in one transaction. Section
    /// order is the correspondence contract. Changed section counts require
    /// manual review because existing instances cannot be matched safely.
    pub fn reimport_source_sections(
        &mut self,
        source_id: u64,
        assets: Vec<MeshAsset>,
        path: String,
    ) -> Result<(), String> {
        let source = self
            .asset_sources
            .iter()
            .find(|s| s.id == source_id)
            .ok_or("Missing asset source")?;
        let count = source.section.ok_or("Source is not sectioned")?.count as usize;
        if assets.len() != count {
            return Err(
                "Section count changed. Import the updated model separately to review placement"
                    .into(),
            );
        }
        let group: Vec<_> = self
            .asset_sources
            .iter()
            .filter(|s| s.path == source.path)
            .cloned()
            .collect();
        let mut new_ids = HashSet::new();
        if assets.iter().any(|a| !new_ids.insert(a.id)) {
            return Err("Updated sections contain identical meshes".into());
        }
        let group_ids: HashSet<_> = group.iter().map(|s| s.id).collect();
        if self
            .asset_sources
            .iter()
            .any(|s| !group_ids.contains(&s.id) && (s.path == path || new_ids.contains(&s.mesh)))
        {
            return Err("Another source owns this path or mesh".into());
        }
        let mut next = self.clone();
        let mut replacements = HashMap::new();
        for part in &group {
            let index = part.section.ok_or("Invalid source section group")?.index as usize;
            let new = assets.get(index).ok_or("Invalid source section index")?.id;
            if self
                .terrains
                .iter()
                .any(|t| t.mesh == part.mesh || t.mesh == new)
            {
                return Err("Cannot replace a generated terrain mesh".into());
            }
            replacements.insert(part.mesh, new);
        }
        for asset in assets {
            next.add_asset(asset)?;
        }
        for object in &mut next.objects {
            if let Some(new) = object.mesh.and_then(|id| replacements.get(&id)) {
                object.mesh = Some(*new);
            }
        }
        for binding in &mut next.vegetation_mesh_bindings {
            if let Some(new) = replacements.get(&binding.mesh) {
                binding.mesh = *new;
            }
        }
        for binding in &mut next.virtual_texture_bindings {
            if let Some(new) = replacements.get(&binding.mesh) {
                binding.mesh = *new;
            }
        }
        for part in &mut next.asset_sources {
            if group_ids.contains(&part.id) {
                part.mesh = replacements[&part.mesh];
                part.path = path.clone();
            }
        }
        let changed: HashSet<_> = replacements
            .iter()
            .filter_map(|(&old, &new)| (old != new).then_some(old))
            .collect();
        next.lod_chains.retain(|c| {
            !changed.contains(&c.base) && !c.levels.iter().any(|l| changed.contains(&l.mesh))
        });
        next.assets
            .retain(|a| !changed.contains(&a.id) || new_ids.contains(&a.id));
        next.validate_assets()?;
        next.validate_virtual_texture_bindings()?;
        next.validate_vegetation_bindings()?;
        next.validate_terrains()?;
        next.validate_mesh_ray_colliders()?;
        next.validate_box_colliders()?;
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
    fn section_sources_round_trip_and_reimport_atomically() {
        let mut scene = Scene::default();
        let mut ids = Vec::new();
        for (index, size) in [1., 2.].into_iter().enumerate() {
            let mesh = scene.add_asset(triangle(size)).unwrap();
            ids.push(
                scene
                    .register_source_part(
                        mesh,
                        "model.glb".into(),
                        Some(SourceSection {
                            index: index as u32,
                            count: 2,
                        }),
                    )
                    .unwrap(),
            );
            scene.objects.push(SceneObject {
                id: index as u64 + 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Section".into(),
                transform: Transform::default(),
            });
        }
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 62\n"));
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let dir = std::env::temp_dir().join(format!("gana-section-source-{}", std::process::id()));
        scene_io::save_bundle(&dir, &scene).unwrap();
        assert_eq!(scene_io::load_bundle(&dir).unwrap(), scene);
        std::fs::remove_dir_all(dir).unwrap();
        let before = scene.clone();
        assert!(scene
            .reimport_source_sections(ids[0], vec![triangle(3.)], "new.glb".into())
            .is_err());
        assert_eq!(scene, before);
        assert!(scene
            .reimport_source(ids[0], triangle(3.), "model.glb".into())
            .is_err());
        scene
            .reimport_source_sections(ids[1], vec![triangle(3.), triangle(4.)], "new.glb".into())
            .unwrap();
        assert_eq!(scene.objects[0].mesh, Some(triangle(3.).id));
        assert_eq!(scene.objects[1].mesh, Some(triangle(4.).id));
        assert!(scene.asset_sources.iter().all(|s| s.path == "new.glb"));
        assert_eq!(scene.asset_sources[1].id, ids[1]);
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
    }

    #[test]
    fn reimport_cannot_alias_a_generated_terrain_mesh() {
        let mut scene = Scene::default();
        let original = scene.add_asset(triangle(1.)).unwrap();
        let source = scene.register_source(original, "rock.glb".into()).unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(original),
            material: None,
            name: "Rock".into(),
            transform: Transform::default(),
        });
        scene.mesh_ray_colliders.push(1);
        let field = crate::HeightField::flat(3, 3, 1., 0.).unwrap();
        let terrain = MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap();
        scene.add_asset(terrain.clone()).unwrap();
        scene.terrains.push(crate::TerrainAsset {
            mesh: terrain.id,
            field,
        });
        let before = scene.clone();
        assert!(scene
            .reimport_source(source, terrain, "rock.glb".into())
            .unwrap_err()
            .contains("terrain"));
        assert_eq!(scene, before);
        scene.validate_mesh_ray_colliders().unwrap();
    }

    #[test]
    fn mesh_usage_distinguishes_scene_references_from_sources() {
        let mut scene = Scene::default();
        let ids: Vec<_> = (1..=5)
            .map(|n| scene.add_asset(triangle(n as f32)).unwrap())
            .collect();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(ids[0]),
            material: None,
            name: "Object".into(),
            transform: Transform::default(),
        });
        scene.lod_chains.push(crate::LodChain {
            base: ids[0],
            levels: vec![crate::LodLevel {
                mesh: ids[1],
                min_distance: 10.,
            }],
        });
        scene.terrains.push(crate::TerrainAsset {
            mesh: ids[2],
            field: crate::HeightField::flat(2, 2, 1., 0.).unwrap(),
        });
        scene
            .vegetation_mesh_bindings
            .push(crate::VegetationMeshBinding {
                species: 1,
                mesh: ids[3],
            });
        scene.register_source(ids[4], "unused.glb".into()).unwrap();
        let usage: HashMap<_, _> = scene
            .mesh_usage()
            .unwrap()
            .into_iter()
            .map(|u| (u.mesh, u))
            .collect();
        assert_eq!(usage[&ids[0]].objects, 1);
        assert!(usage[&ids[0]].lod && usage[&ids[1]].lod);
        assert!(usage[&ids[2]].terrain && usage[&ids[3]].vegetation);
        assert!(usage[&ids[4]].source);
        assert!(!usage[&ids[4]].is_scene_referenced());
        scene.objects[0].mesh = Some(0);
        assert!(scene.mesh_usage().is_err());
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
    fn reimport_rebinds_vegetation_and_rejects_generated_terrain() {
        let mut scene = Scene::default();
        let old = scene.add_asset(triangle(1.)).unwrap();
        let source = scene.register_source(old, "plant.glb".into()).unwrap();
        scene.vegetation_profile = Some(
            crate::VegetationProfile::new(
                crate::VegetationSettings {
                    spacing: 2.,
                    density: 0.8,
                    max_slope_degrees: 35.,
                    seed: 42,
                },
                vec![crate::VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [0.8, 1.2],
                }],
                crate::VegetationLod::new(10., 30., 60., 0.3, 9).unwrap(),
            )
            .unwrap(),
        );
        scene
            .vegetation_mesh_bindings
            .push(crate::VegetationMeshBinding {
                species: 1,
                mesh: old,
            });
        let replacement = triangle(2.);
        let new = replacement.id;
        scene
            .reimport_source(source, replacement, "plant.glb".into())
            .unwrap();
        assert_eq!(scene.vegetation_mesh_bindings[0].mesh, new);
        assert!(scene.asset(old).is_none());
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();

        let field = crate::HeightField::flat(3, 3, 1., 0.).unwrap();
        let terrain = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(crate::TerrainAsset {
            mesh: terrain,
            field,
        });
        let terrain_source = scene
            .register_source(terrain, "terrain.obj".into())
            .unwrap();
        let before = scene.clone();
        assert!(scene
            .reimport_source(terrain_source, triangle(3.), "terrain.obj".into())
            .is_err());
        assert_eq!(scene, before);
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
