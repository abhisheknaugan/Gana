use crate::{CellCoord, PartitionBounds, Scene, WorldPartition};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A scene split by root ownership. Children stay with their root even across cell boundaries.
pub struct WorldSceneCells {
    pub cell_size: f64,
    /// Lighting, lights and the scene graph live here once for the whole world.
    pub global: Scene,
    pub cells: BTreeMap<CellCoord, Scene>,
    /// Actual horizontal extent of each cell's owned hierarchy, including overhangs.
    pub coverage: BTreeMap<CellCoord, PartitionBounds>,
}

impl WorldSceneCells {
    fn include_moving_box(
        bounds: &mut PartitionBounds,
        cell: PartitionBounds,
        collider: &crate::BoxCollider,
        object: &crate::SceneObject,
    ) {
        for (axis, local) in [(0, 0), (1, 2)] {
            let extent = f64::from(collider.half_extents[local] * object.transform.scale[local]);
            bounds.min[axis] = bounds.min[axis].min(cell.min[axis] - extent);
            bounds.max[axis] = bounds.max[axis].max(cell.max[axis] + extent);
        }
    }

    /// Combine resident cells with global data, deduplicating shared resources.
    pub fn combine<'a>(
        global: &Scene,
        cells: impl IntoIterator<Item = &'a Scene>,
    ) -> Result<Scene, String> {
        if !global.objects.is_empty()
            || !global.box_colliders.is_empty()
            || !global.box_distance_limits.is_empty()
            || !global.box_collision_filters.is_empty()
            || !global.prefab_links.is_empty()
            || !global.terrains.is_empty()
            || !global.lod_chains.is_empty()
            || !global.asset_sources.is_empty()
        {
            return Err("World global scene contains cell data".into());
        }
        global.validate_vegetation_bindings()?;
        global.validate_virtual_texture_bindings()?;
        if global.assets.iter().any(|asset| {
            !global
                .vegetation_mesh_bindings
                .iter()
                .any(|b| b.mesh == asset.id)
        }) {
            return Err("World global scene contains unbound mesh assets".into());
        }
        let mut result = global.clone();
        let mut assets: BTreeMap<_, _> = global.assets.iter().map(|a| (a.id, a.clone())).collect();
        let mut sources = BTreeMap::new();
        let mut chains = BTreeMap::new();
        let mut terrains = BTreeMap::new();
        let mut audio = BTreeMap::new();
        let mut virtual_bindings: BTreeMap<_, _> = global
            .virtual_texture_bindings
            .iter()
            .map(|binding| (binding.key(), binding.clone()))
            .collect();
        for cell in cells {
            if cell.continuous_box_collisions
                || !cell.point_lights.is_empty()
                || !cell.spot_lights.is_empty()
                || cell.localization_catalog.is_some()
                || cell.cinematic_timeline.is_some()
                || cell.scene_camera.is_some()
                || cell.reflection_probe.is_some()
                || cell.visual_graph.is_some()
                || cell.visual_ui.is_some()
            {
                return Err("World cell contains global data".into());
            }
            cell.validate_virtual_texture_bindings()?;
            for binding in &cell.virtual_texture_bindings {
                if let Some(previous) = virtual_bindings.insert(binding.key(), binding.clone()) {
                    if previous != *binding {
                        return Err("Conflicting world virtual texture bindings".into());
                    }
                }
            }
            result.objects.extend(cell.objects.iter().cloned());
            result
                .audio_emitters
                .extend(cell.audio_emitters.iter().cloned());
            result.audio_zones.extend(cell.audio_zones.iter().copied());
            result
                .particle_emitters
                .extend(cell.particle_emitters.iter().cloned());
            result
                .mesh_ray_colliders
                .extend(cell.mesh_ray_colliders.iter().copied());
            for clip in &cell.audio_clips {
                if let Some(previous) = audio.insert(clip.id, clip.clone()) {
                    if previous != *clip {
                        return Err("Conflicting world audio clips".into());
                    }
                }
            }
            result
                .box_colliders
                .extend(cell.box_colliders.iter().copied());
            result
                .box_collision_filters
                .extend(cell.box_collision_filters.iter().copied());
            result
                .box_distance_limits
                .extend(cell.box_distance_limits.iter().copied());
            result
                .prefab_links
                .extend(cell.prefab_links.iter().cloned());
            for asset in &cell.assets {
                if let Some(previous) = assets.insert(asset.id, asset.clone()) {
                    if previous != *asset {
                        return Err("Conflicting world mesh assets".into());
                    }
                }
            }
            for source in &cell.asset_sources {
                if let Some(previous) = sources.insert(source.mesh, source.clone()) {
                    if previous != *source {
                        return Err("Conflicting world asset sources".into());
                    }
                }
            }
            for chain in &cell.lod_chains {
                if let Some(previous) = chains.insert(chain.base, chain.clone()) {
                    if previous != *chain {
                        return Err("Conflicting world LOD chains".into());
                    }
                }
            }
            for terrain in &cell.terrains {
                if let Some(previous) = terrains.insert(terrain.mesh, terrain.clone()) {
                    if previous != *terrain {
                        return Err("Conflicting world terrain assets".into());
                    }
                }
            }
        }
        result.audio_clips = audio.into_values().collect();
        result.virtual_texture_bindings = virtual_bindings.into_values().collect();
        result.assets = assets.into_values().collect();
        result.asset_sources = sources.into_values().collect();
        result.lod_chains = chains.into_values().collect();
        result.terrains = terrains.into_values().collect();
        result.objects.sort_by_key(|o| o.id);
        result.box_colliders.sort_by_key(|c| c.object);
        result.box_collision_filters.sort_by_key(|c| c.object);
        result.prefab_links.sort_by_key(|l| l.root);
        result.world_transforms()?;
        result.validate_assets()?;
        result.validate_virtual_texture_bindings()?;
        result.validate_terrains()?;
        result.validate_box_colliders()?;
        result.validate_box_collision_filters()?;
        result.validate_box_distance_limits()?;
        result.validate_mesh_ray_colliders()?;
        result.validate_audio()?;
        result.validate_particles()?;
        result.validate_vegetation_bindings()?;
        result.validate_prefab_links()?;
        Ok(result)
    }

    pub fn catalog(&self) -> Result<crate::WorldCellCatalog, String> {
        crate::WorldCellCatalog::new(self.cell_size, self.coverage.clone())
    }

    /// Validate a scene as one owning cell and calculate its horizontal coverage.
    /// This avoids copying meshes, audio and other assets into a new split scene.
    pub fn coverage_in_cell(
        scene: &Scene,
        cell_size: f64,
        owner: CellCoord,
    ) -> Result<Option<PartitionBounds>, String> {
        scene.validate_assets()?;
        scene.validate_virtual_texture_bindings()?;
        scene.validate_box_colliders()?;
        scene.validate_box_collision_filters()?;
        scene.validate_box_distance_limits()?;
        scene.validate_mesh_ray_colliders()?;
        scene.validate_audio()?;
        scene.validate_particles()?;
        scene.validate_vegetation_bindings()?;
        scene.validate_terrains()?;
        scene.validate_prefab_links()?;
        let transforms = scene.world_transforms()?;
        let index = WorldPartition::from_scene_transforms(scene, cell_size, &transforms)?;
        let mut coverage: Option<PartitionBounds> = None;
        for (object, transform) in scene.objects.iter().zip(transforms) {
            if object.parent.is_none() {
                let p = transform.translation;
                if index.cell_at([f64::from(p[0]), f64::from(p[2])])? != owner {
                    return Err("World object belongs to another cell".into());
                }
            }
            let bounds = index.bounds(object.id).ok_or("Missing world bounds")?;
            if let Some(coverage) = &mut coverage {
                for axis in 0..2 {
                    coverage.min[axis] = coverage.min[axis].min(bounds.min[axis]);
                    coverage.max[axis] = coverage.max[axis].max(bounds.max[axis]);
                }
            } else {
                coverage = Some(bounds);
            }
        }
        // A moving body may travel anywhere in its owning cell. Keep that
        // cell discoverable even after it leaves its authored bounds.
        if let Some(bounds) = &mut coverage {
            for collider in scene.box_colliders.iter().filter(|c| c.body.is_some()) {
                let object = scene
                    .objects
                    .iter()
                    .find(|o| o.id == collider.object)
                    .ok_or("Missing dynamic object")?;
                Self::include_moving_box(bounds, index.cell_bounds(owner), collider, object);
            }
        }
        Ok(coverage)
    }

    pub fn split(scene: &Scene, cell_size: f64) -> Result<Self, String> {
        scene.validate_assets()?;
        scene.validate_virtual_texture_bindings()?;
        scene.validate_box_colliders()?;
        scene.validate_box_collision_filters()?;
        scene.validate_mesh_ray_colliders()?;
        scene.validate_audio()?;
        scene.validate_particles()?;
        scene.validate_vegetation_bindings()?;
        scene.validate_terrains()?;
        scene.validate_prefab_links()?;
        let transforms = scene.world_transforms()?;
        let index = WorldPartition::from_scene_transforms(scene, cell_size, &transforms)?;
        let mut owners = HashMap::<u64, CellCoord>::new();
        let mut cells = BTreeMap::<CellCoord, Scene>::new();
        let mut coverage = BTreeMap::<CellCoord, PartitionBounds>::new();
        for (i, _) in scene.hierarchy_order()? {
            let object = &scene.objects[i];
            let cell = if let Some(parent) = object.parent {
                *owners.get(&parent).ok_or("Missing world parent")?
            } else {
                let p = transforms[i].translation;
                index.cell_at([p[0] as f64, p[2] as f64])?
            };
            owners.insert(object.id, cell);
            cells.entry(cell).or_default().objects.push(object.clone());
            let bounds = index.bounds(object.id).ok_or("Missing world bounds")?;
            coverage
                .entry(cell)
                .and_modify(|b| {
                    for axis in 0..2 {
                        b.min[axis] = b.min[axis].min(bounds.min[axis]);
                        b.max[axis] = b.max[axis].max(bounds.max[axis]);
                    }
                })
                .or_insert(bounds);
        }
        for collider in &scene.box_colliders {
            let cell = owners
                .get(&collider.object)
                .ok_or("Missing collider owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .box_colliders
                .push(*collider);
            if collider.body.is_some() {
                let bounds = index.cell_bounds(*cell);
                let existing = coverage.get_mut(cell).ok_or("Missing world coverage")?;
                let object = scene
                    .objects
                    .iter()
                    .find(|o| o.id == collider.object)
                    .ok_or("Missing dynamic object")?;
                Self::include_moving_box(existing, bounds, collider, object);
            }
        }
        for filter in &scene.box_collision_filters {
            let cell = owners
                .get(&filter.object)
                .ok_or("Missing collision filter owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .box_collision_filters
                .push(*filter);
        }
        for limit in &scene.box_distance_limits {
            let a = owners.get(&limit.a).ok_or("Missing distance limit owner")?;
            let b = owners.get(&limit.b).ok_or("Missing distance limit owner")?;
            if a != b {
                return Err("Box distance limit crosses world cells".into());
            }
            cells
                .get_mut(a)
                .ok_or("Missing world cell")?
                .box_distance_limits
                .push(*limit);
        }
        for &object in &scene.mesh_ray_colliders {
            let cell = owners.get(&object).ok_or("Missing mesh collider owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .mesh_ray_colliders
                .push(object);
        }
        for emitter in &scene.audio_emitters {
            let cell = owners
                .get(&emitter.object)
                .ok_or("Missing audio emitter owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .audio_emitters
                .push(emitter.clone());
        }
        for emitter in &scene.particle_emitters {
            let cell = owners
                .get(&emitter.object)
                .ok_or("Missing particle emitter owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .particle_emitters
                .push(emitter.clone());
        }
        for zone in &scene.audio_zones {
            let cell = owners.get(&zone.object).ok_or("Missing audio zone owner")?;
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .audio_zones
                .push(*zone);
        }
        for link in &scene.prefab_links {
            let cell = owners.get(&link.root).ok_or("Missing prefab owner")?;
            if link
                .members
                .iter()
                .any(|m| owners.get(&m.object) != Some(cell))
            {
                return Err("Prefab members cross world root ownership".into());
            }
            cells
                .get_mut(cell)
                .ok_or("Missing world cell")?
                .prefab_links
                .push(link.clone());
        }
        let assets: HashMap<_, _> = scene.assets.iter().map(|a| (a.id, a)).collect();
        let sources: HashMap<_, _> = scene.asset_sources.iter().map(|s| (s.mesh, s)).collect();
        let terrains: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, t)).collect();
        let chains: HashMap<_, _> = scene.lod_chains.iter().map(|c| (c.base, c)).collect();
        let mut bindings: HashMap<_, Vec<_>> = HashMap::new();
        for binding in &scene.virtual_texture_bindings {
            bindings.entry(binding.mesh).or_default().push(binding);
        }
        for cell in cells.values_mut() {
            let clips: BTreeSet<_> = cell.audio_emitters.iter().map(|e| e.clip).collect();
            cell.audio_clips = scene
                .audio_clips
                .iter()
                .filter(|c| clips.contains(&c.id))
                .cloned()
                .collect();
            let bases: BTreeSet<_> = cell.objects.iter().filter_map(|o| o.mesh).collect();
            let mut meshes = bases.clone();
            for chain in bases.iter().filter_map(|id| chains.get(id)) {
                meshes.extend(chain.levels.iter().map(|l| l.mesh));
                cell.lod_chains.push((*chain).clone());
            }
            cell.assets = meshes
                .iter()
                .map(|id| {
                    assets
                        .get(id)
                        .map(|a| (*a).clone())
                        .ok_or("Missing world asset")
                })
                .collect::<Result<_, _>>()?;
            cell.asset_sources = meshes
                .iter()
                .filter_map(|id| sources.get(id).map(|s| (*s).clone()))
                .collect();
            cell.virtual_texture_bindings = meshes
                .iter()
                .filter_map(|id| bindings.get(id))
                .flatten()
                .map(|binding| (*binding).clone())
                .collect();
            cell.terrains = meshes
                .iter()
                .filter_map(|id| terrains.get(id).map(|t| (*t).clone()))
                .collect();
            cell.world_transforms()?;
            cell.validate_assets()?;
            cell.validate_virtual_texture_bindings()?;
            cell.validate_box_colliders()?;
            cell.validate_box_collision_filters()?;
            cell.validate_box_distance_limits()?;
            cell.validate_mesh_ray_colliders()?;
            cell.validate_audio()?;
            cell.validate_particles()?;
            cell.validate_terrains()?;
            cell.validate_prefab_links()?;
        }
        let global = Scene {
            assets: scene
                .assets
                .iter()
                .filter(|a| {
                    scene
                        .vegetation_mesh_bindings
                        .iter()
                        .any(|b| b.mesh == a.id)
                })
                .cloned()
                .collect(),
            virtual_texture_bindings: scene
                .virtual_texture_bindings
                .iter()
                .filter(|binding| {
                    scene
                        .vegetation_mesh_bindings
                        .iter()
                        .any(|b| b.mesh == binding.mesh)
                })
                .cloned()
                .collect(),
            vegetation_profile: scene.vegetation_profile.clone(),
            vegetation_density: scene.vegetation_density.clone(),
            vegetation_mesh_bindings: scene.vegetation_mesh_bindings.clone(),
            lighting: scene.lighting,
            weather: scene.weather.clone(),
            continuous_box_collisions: scene.continuous_box_collisions,
            post_processing: scene.post_processing,
            water_waves: scene.water_waves.clone(),
            point_lights: scene.point_lights.clone(),
            spot_lights: scene.spot_lights.clone(),
            localization_catalog: scene.localization_catalog.clone(),
            cinematic_timeline: scene.cinematic_timeline.clone(),
            visual_graph: scene.visual_graph.clone(),
            visual_ui: scene.visual_ui.clone(),
            player_start: scene.player_start,
            scene_camera: scene.scene_camera,
            reflection_probe: scene.reflection_probe,
            player_hud: scene.player_hud,
            ..Default::default()
        };
        Ok(Self {
            cell_size,
            global,
            cells,
            coverage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SceneObject, Transform};

    #[test]
    fn continuous_boxes_are_global_across_world_cells() {
        let scene = Scene {
            continuous_box_collisions: true,
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Object".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let split = WorldSceneCells::split(&scene, 32.).unwrap();
        assert!(split.global.continuous_box_collisions);
        assert!(split
            .cells
            .values()
            .all(|cell| !cell.continuous_box_collisions));
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert!(combined.continuous_box_collisions);
        let invalid = Scene {
            continuous_box_collisions: true,
            ..Default::default()
        };
        assert!(WorldSceneCells::combine(&Scene::default(), [&invalid]).is_err());
    }

    #[test]
    fn global_water_waves_survive_world_split() {
        let scene = Scene {
            water_waves: crate::WaterWaves::new(vec![]).unwrap(),
            ..Default::default()
        };
        let split = WorldSceneCells::split(&scene, 32.).unwrap();
        assert_eq!(split.global.water_waves, scene.water_waves);
        assert_eq!(
            WorldSceneCells::combine(&split.global, split.cells.values())
                .unwrap()
                .water_waves,
            scene.water_waves
        );
    }

    #[test]
    fn reflection_probe_remains_global_across_world_cells() {
        let scene = Scene {
            reflection_probe: Some(crate::SceneReflectionProbe::default()),
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Object".into(),
                transform: Transform::default(),
            }],
            ..Default::default()
        };
        let split = WorldSceneCells::split(&scene, 32.).unwrap();
        assert_eq!(split.global.reflection_probe, scene.reflection_probe);
        assert!(split
            .cells
            .values()
            .all(|cell| cell.reflection_probe.is_none()));
        assert_eq!(
            WorldSceneCells::combine(&split.global, split.cells.values())
                .unwrap()
                .reflection_probe,
            scene.reflection_probe
        );
        let mut invalid = split.cells.values().next().unwrap().clone();
        invalid.reflection_probe = scene.reflection_probe;
        assert!(WorldSceneCells::combine(&split.global, [&invalid]).is_err());
    }

    #[test]
    fn global_post_processing_survives_world_split() {
        let mut scene = Scene::default();
        scene.post_processing.strength = 1.7;
        scene.post_processing.bloom = false;
        let split = WorldSceneCells::split(&scene, 32.).unwrap();
        assert_eq!(split.global.post_processing, scene.post_processing);
        assert_eq!(
            WorldSceneCells::combine(&split.global, split.cells.values())
                .unwrap()
                .post_processing,
            scene.post_processing
        );
    }

    #[test]
    fn combine_deduplicates_shared_assets_and_rejects_duplicate_objects() {
        use crate::{Mesh, MeshAsset};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let asset = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        for (id, x) in [(1, 1.), (2, 21.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(asset),
                material: None,
                name: format!("Triangle {id}"),
                transform: Transform {
                    position: [x, 0., 1.],
                    ..Default::default()
                },
            });
        }
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined, scene);
        assert!(
            WorldSceneCells::combine(&split.global, [split.cells.values().next().unwrap(); 2])
                .is_err()
        );
    }

    #[test]
    fn virtual_bindings_follow_shared_meshes_across_cells() {
        use crate::{Material, MaterialTextureChannel, Mesh, MeshAsset, VirtualTextureBinding};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Shared".into(), mesh).unwrap())
            .unwrap();
        for (id_object, x) in [(1, 1.), (2, 21.)] {
            scene.objects.push(SceneObject {
                id: id_object,
                parent: None,
                mesh: Some(id),
                material: None,
                name: "Shared instance".into(),
                transform: Transform {
                    position: [x, 0., 1.],
                    ..Default::default()
                },
            });
        }
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "textures/rock.gvt".into(),
            })
            .unwrap();
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        assert_eq!(split.cells.len(), 2);
        assert!(split
            .cells
            .values()
            .all(|cell| cell.virtual_texture_bindings == scene.virtual_texture_bindings));
        let resident =
            WorldSceneCells::combine(&split.global, split.cells.values().take(1)).unwrap();
        assert_eq!(
            resident.virtual_texture_bindings,
            scene.virtual_texture_bindings
        );
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined, scene);
        let mut changed = split.cells.values().last().unwrap().clone();
        changed.virtual_texture_bindings[0].manifest = "textures/other.gvt".into();
        assert!(WorldSceneCells::combine(
            &split.global,
            [split.cells.values().next().unwrap(), &changed]
        )
        .unwrap_err()
        .contains("Conflicting world virtual texture"));
    }

    #[test]
    fn vegetation_virtual_bindings_remain_global_without_resident_cells() {
        use crate::{
            Material, MaterialTextureChannel, Mesh, MeshAsset, VegetationLod,
            VegetationMeshBinding, VegetationProfile, VegetationSettings, VegetationSpecies,
            VirtualTextureBinding,
        };
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Tree".into(), mesh).unwrap())
            .unwrap();
        scene.vegetation_profile = Some(
            VegetationProfile::new(
                VegetationSettings {
                    spacing: 2.,
                    density: 0.7,
                    max_slope_degrees: 35.,
                    seed: 42,
                },
                vec![VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [0.8, 1.2],
                }],
                VegetationLod::new(10., 30., 50., 0.2, 8).unwrap(),
            )
            .unwrap(),
        );
        scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
            species: 1,
            mesh: id,
        });
        scene.vegetation_density = Some(std::sync::Arc::new(
            crate::VegetationDensityMap::new([0., 0.], 10., 2, 2, vec![0, 255, 255, 0]).unwrap(),
        ));
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: MaterialTextureChannel::BaseColor,
                manifest: "textures/tree.gvt".into(),
            })
            .unwrap();
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        assert!(split.cells.is_empty());
        assert_eq!(split.global.vegetation_density, scene.vegetation_density);
        assert_eq!(
            split.global.virtual_texture_bindings,
            scene.virtual_texture_bindings
        );
        assert_eq!(WorldSceneCells::combine(&split.global, []).unwrap(), scene);
    }

    #[test]
    fn split_preserves_shared_audio_and_resident_references() {
        let mut scene = Scene::default();
        for (id, x) in [(1, 1.), (2, 21.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Speaker {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
            scene.audio_emitters.push(crate::AudioEmitter {
                object: id,
                clip: 7,
                ..Default::default()
            });
        }
        scene.audio_clips.push(crate::SceneAudioClip {
            id: 7,
            clip: crate::AudioClip::new(8_000, 1, vec![0.5]).unwrap(),
        });
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        assert_eq!(split.cells.len(), 2);
        assert!(split.cells.values().all(|cell| cell.audio_clips.len() == 1));
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined, scene);
        let resident =
            WorldSceneCells::combine(&split.global, split.cells.values().take(1)).unwrap();
        assert_eq!(resident.audio_emitters.len(), 1);
        resident.validate_audio().unwrap();
    }

    #[test]
    fn moving_boxes_expand_catalog_coverage_to_their_entire_cell() {
        let mut scene = Scene::default();
        scene.objects.push(crate::SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Moving box".into(),
            transform: crate::Transform {
                position: [1., 0., 1.],
                scale: [2.; 3],
                ..Default::default()
            },
        });
        scene.box_colliders.push(crate::BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(crate::BoxBody::default()),
        });
        let split = WorldSceneCells::split(&scene, 100.).unwrap();
        let owner = CellCoord { x: 0, z: 0 };
        let bounds = split.coverage[&owner];
        assert_eq!(bounds.min, [-1., -1.]);
        assert_eq!(bounds.max, [101., 101.]);
        assert_eq!(
            WorldSceneCells::coverage_in_cell(&split.cells[&owner], 100., owner).unwrap(),
            Some(bounds)
        );
        assert_eq!(
            split.catalog().unwrap().near([99., 99.], 0.).unwrap(),
            vec![owner]
        );
    }

    #[test]
    fn single_cell_coverage_matches_split_for_transformed_hierarchies() {
        let mut scene = Scene::default();
        for i in 0..24_u64 {
            let root = i * 2 + 1;
            scene.objects.push(SceneObject {
                id: root,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Root {i}"),
                transform: Transform {
                    position: [i as f32 * 3. - 30., 0., (i % 3) as f32 * 4.],
                    rotation: [0., i as f32 * 13., 0.],
                    scale: [1., 2., 1.5],
                },
            });
            scene.objects.push(SceneObject {
                id: root + 1,
                parent: Some(root),
                mesh: None,
                material: None,
                name: format!("Child {i}"),
                transform: Transform {
                    position: [2., 1., -1.],
                    ..Default::default()
                },
            });
        }
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        for (&cell, scene) in &split.cells {
            assert_eq!(
                WorldSceneCells::coverage_in_cell(scene, 10., cell).unwrap(),
                Some(split.coverage[&cell])
            );
        }
    }

    #[test]
    fn split_keeps_hierarchies_and_records_overhangs() {
        let object = |id, parent, x| SceneObject {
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
            objects: vec![
                object(1, None, 1.),
                object(2, Some(1), 20.),
                object(3, None, 15.),
            ],
            localization_catalog: Some("gana-localization 1\nfallback en\n".into()),
            cinematic_timeline: Some("gana-cinematic 1\n".into()),
            scene_camera: Some(crate::SceneCamera {
                position: [3., 4., 5.],
                yaw: 0.,
                pitch: 0.,
            }),
            visual_graph: Some("gana-graph 1\nnode 1 start\n".into()),
            visual_ui: Some("gana-ui 1\n".into()),
            ..Default::default()
        };
        let split = WorldSceneCells::split(&scene, 10.).unwrap();
        let first = CellCoord { x: 0, z: 0 };
        assert_eq!(split.cells.len(), 2);
        assert_eq!(split.cells[&first].objects.len(), 2);
        assert_eq!(
            split.cells[&first].world_transforms().unwrap()[1].translation[0],
            21.
        );
        assert_eq!(split.coverage[&first].max[0], 21.5);
        assert_eq!(
            WorldSceneCells::coverage_in_cell(&split.cells[&first], 10., first).unwrap(),
            Some(split.coverage[&first])
        );
        assert!(WorldSceneCells::coverage_in_cell(&scene, 10., first).is_err());
        assert_eq!(
            split.global.localization_catalog,
            scene.localization_catalog
        );
        assert!(split.cells[&first].localization_catalog.is_none());
        assert_eq!(split.global.cinematic_timeline, scene.cinematic_timeline);
        assert!(split.cells[&first].cinematic_timeline.is_none());
        assert_eq!(split.global.visual_graph, scene.visual_graph);
        assert!(split.cells[&first].visual_graph.is_none());
        assert_eq!(split.global.visual_ui, scene.visual_ui);
        assert!(split.cells[&first].visual_ui.is_none());
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined.localization_catalog, scene.localization_catalog);
        assert_eq!(combined.cinematic_timeline, scene.cinematic_timeline);
        assert_eq!(combined.scene_camera, scene.scene_camera);
        assert_eq!(combined.visual_ui, scene.visual_ui);
        let mut invalid_cell = split.cells[&first].clone();
        invalid_cell.scene_camera = scene.scene_camera;
        assert!(WorldSceneCells::combine(&split.global, [&invalid_cell]).is_err());
    }
}
