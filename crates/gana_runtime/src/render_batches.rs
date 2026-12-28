use crate::MeshLodSelector;
use gana_core::{
    Affine, Material, Mesh, Scene, Transform, VegetationInstance, WorldTransformCache,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderInstance {
    pub object: u64,
    pub world: Affine,
}

/// A renderer can submit these instances with one mesh and material override.
#[derive(Clone, Debug)]
pub struct RenderBatch {
    pub mesh: u64,
    pub material: Option<Material>,
    pub mirrored: bool,
    pub instances: Vec<RenderInstance>,
}

/// Work reported by a CPU-frustum-filtered static scene build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrustumCullStats {
    /// Static mesh objects whose conservative union bounds overlap the frustum.
    pub broadphase_candidates: usize,
    /// Indexed static mesh objects rejected by the hierarchy.
    pub broadphase_rejected: usize,
    /// Non-terrain objects with a selected, valid mesh that reached the frustum test.
    pub tested_objects: usize,
    /// Tested objects whose selected mesh bounds fell completely outside the frustum.
    pub culled_objects: usize,
    /// Instances retained in the output batches.
    pub visible_instances: usize,
    /// Batches after material grouping and instance-limit chunking.
    pub draw_batches: usize,
}

/// Maps a vegetation species to an existing renderable mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationRenderBinding {
    pub species: u32,
    pub mesh: u64,
    pub material: Option<Material>,
}

/// CPU bounds-test workload for a vegetation view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VegetationCullStats {
    pub tested: usize,
    pub culled: usize,
    pub visible: usize,
    pub batches: usize,
}

/// Identifies a batch buffer across frames. Chunk distinguishes batches split by the instance limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InstanceBufferKey {
    pub mesh: u64,
    pub material: Option<[u32; 9]>,
    pub mirrored: bool,
    pub chunk: usize,
}

/// Assign the same stable buffer keys to batches for uploads and draws.
pub(crate) fn keyed_batches(
    batches: &[RenderBatch],
) -> impl Iterator<Item = (InstanceBufferKey, &RenderBatch)> {
    let mut chunks = BTreeMap::new();
    batches.iter().map(move |batch| {
        let group = (
            batch.mesh,
            batch.material.map(|m| m.all_factors().map(f32::to_bits)),
            batch.mirrored,
        );
        let chunk = chunks.entry(group).or_insert(0);
        let key = InstanceBufferKey {
            mesh: group.0,
            material: group.1,
            mirrored: group.2,
            chunk: *chunk,
        };
        *chunk += 1;
        (key, batch)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum InstanceBufferUpdate {
    Write {
        key: InstanceBufferKey,
        length: usize,
        ranges: Vec<Range<usize>>,
    },
    Remove(InstanceBufferKey),
}

/// Tracks changed instance slots for a renderer. Ranges refer to the current batch's instances.
#[derive(Default)]
pub struct InstanceUploadTracker {
    previous: BTreeMap<InstanceBufferKey, Arc<[RenderInstance]>>,
    force_write: bool,
}

impl InstanceUploadTracker {
    pub fn clear(&mut self) {
        self.previous.clear();
        self.force_write = false;
    }

    /// Mark all tracked buffers unknown after device loss or recreation.
    /// The next update rewrites every live buffer and removes stale keys.
    pub fn invalidate_device_state(&mut self) {
        self.force_write = true;
    }

    /// The consumer may have applied any subset of a failed upload. Remember
    /// both sets of keys and rewrite every surviving buffer on the next update.
    pub(crate) fn mark_unknown(&mut self, attempted: &Self) {
        for (key, instances) in &attempted.previous {
            self.previous
                .entry(*key)
                .or_insert_with(|| instances.clone());
        }
        self.force_write = true;
    }

    pub fn update(&mut self, batches: &[RenderBatch]) -> Vec<InstanceBufferUpdate> {
        let (updates, next) = self.stage(batches);
        *self = next;
        updates
    }

    pub(crate) fn stage(&self, batches: &[RenderBatch]) -> (Vec<InstanceBufferUpdate>, Self) {
        let mut next = BTreeMap::new();
        let mut updates = Vec::new();
        for (key, batch) in keyed_batches(batches) {
            let unchanged = self
                .previous
                .get(&key)
                .filter(|snapshot| snapshot.as_ref() == batch.instances.as_slice());
            if let Some(snapshot) = unchanged {
                next.insert(key, Arc::clone(snapshot));
                if !self.force_write {
                    continue;
                }
            }
            let old = if self.force_write {
                None
            } else {
                self.previous.get(&key)
            };
            let mut ranges = Vec::new();
            let mut start = None;
            for (i, instance) in batch.instances.iter().enumerate() {
                if old.and_then(|v| v.get(i)) != Some(instance) {
                    start.get_or_insert(i);
                } else if let Some(begin) = start.take() {
                    ranges.push(begin..i);
                }
            }
            if let Some(begin) = start {
                ranges.push(begin..batch.instances.len());
            }
            if old.is_none_or(|v| v.len() != batch.instances.len()) || !ranges.is_empty() {
                updates.push(InstanceBufferUpdate::Write {
                    key,
                    length: batch.instances.len(),
                    ranges,
                });
            }
            if unchanged.is_none() {
                next.insert(key, Arc::from(batch.instances.as_slice()));
            }
        }
        for key in self.previous.keys().filter(|key| !next.contains_key(key)) {
            updates.push(InstanceBufferUpdate::Remove(*key));
        }
        (
            updates,
            Self {
                previous: next,
                force_write: false,
            },
        )
    }
}

#[derive(Default)]
pub struct RenderBatcher {
    lod: MeshLodSelector,
    visibility: crate::runtime_visibility::RuntimeVisibility,
    transforms: WorldTransformCache,
}

impl RenderBatcher {
    pub fn clear(&mut self) {
        self.lod.clear();
        self.visibility = crate::runtime_visibility::RuntimeVisibility::default();
        self.transforms.clear();
    }

    /// Build instanced batches for visible vegetation. Site IDs are render-only
    /// identifiers and do not refer to scene objects.
    pub fn build_vegetation(
        &mut self,
        scene: &Scene,
        instances: &[VegetationInstance],
        bindings: &[VegetationRenderBinding],
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        self.build_vegetation_filtered(scene, instances, bindings, max_instances, None)
            .map(|(batches, _)| batches)
    }

    /// Cull placements against transformed mesh bounds before grouping and uploading.
    pub fn build_vegetation_in_frustum(
        &mut self,
        scene: &Scene,
        instances: &[VegetationInstance],
        bindings: &[VegetationRenderBinding],
        max_instances: usize,
        frustum: &crate::ViewFrustum,
    ) -> Result<(Vec<RenderBatch>, VegetationCullStats), String> {
        self.build_vegetation_filtered(scene, instances, bindings, max_instances, Some(frustum))
    }

    fn build_vegetation_filtered(
        &mut self,
        scene: &Scene,
        instances: &[VegetationInstance],
        bindings: &[VegetationRenderBinding],
        max_instances: usize,
        frustum: Option<&crate::ViewFrustum>,
    ) -> Result<(Vec<RenderBatch>, VegetationCullStats), String> {
        use std::collections::HashSet;
        let mut stats = VegetationCullStats::default();
        if max_instances == 0 || bindings.len() > 64 || instances.len() > 4_000_000 {
            return Err("Invalid vegetation batch limits".into());
        }
        let mut species = BTreeMap::new();
        for binding in bindings {
            let mesh = scene
                .asset(binding.mesh)
                .ok_or("Invalid vegetation render binding")?;
            let bounds = mesh.mesh.bounds();
            // The origin-centered sphere encloses the mesh under any yaw.
            let radius = (0..3)
                .map(|axis| bounds[0][axis].abs().max(bounds[1][axis].abs()))
                .fold(0f32, f32::hypot)
                * 1.0001;
            if binding.species == 0
                || species
                    .insert(binding.species, (binding, bounds, radius))
                    .is_some()
            {
                return Err("Invalid vegetation render binding".into());
            }
            if let Some(material) = binding.material {
                material.validate()?;
            }
        }
        let mut sites = HashSet::with_capacity(instances.len());
        let mut groups = BTreeMap::<(u64, Option<[u32; 9]>), RenderBatch>::new();
        for instance in instances {
            if !sites.insert(instance.site)
                || !instance.position.iter().all(|v| v.is_finite())
                || !instance.yaw_degrees.is_finite()
                || !instance.scale.is_finite()
                || instance.scale <= 0.
            {
                return Err("Invalid or duplicate vegetation instance".into());
            }
            let (binding, bounds, radius) = species
                .get(&instance.species)
                .ok_or("Missing vegetation render binding")?;
            let transform = Transform {
                position: instance.position.map(|v| v as f32),
                rotation: [0., instance.yaw_degrees as f32, 0.],
                scale: [instance.scale as f32; 3],
            };
            if !transform
                .position
                .iter()
                .chain(&transform.rotation)
                .chain(&transform.scale)
                .all(|v| v.is_finite())
                || transform.scale[0] <= 0.
            {
                return Err("Vegetation transform exceeds render range".into());
            }
            if let Some(frustum) = frustum {
                stats.tested += 1;
                if !frustum.intersects_sphere(transform.position, radius * transform.scale[0]) {
                    stats.culled += 1;
                    continue;
                }
            }
            let world = Affine::from_transform(&transform);
            if let Some(frustum) = frustum {
                if !frustum.intersects_bounds(*bounds, world) {
                    stats.culled += 1;
                    continue;
                }
            }
            stats.visible += 1;
            let key = (
                binding.mesh,
                binding.material.map(|m| m.all_factors().map(f32::to_bits)),
            );
            let batch = groups.entry(key).or_insert_with(|| RenderBatch {
                mesh: binding.mesh,
                material: binding.material,
                mirrored: false,
                instances: Vec::new(),
            });
            let object =
                (u64::from(instance.site[0] as u32) << 32) | u64::from(instance.site[1] as u32);
            batch.instances.push(RenderInstance { object, world });
        }
        let mut result = Vec::new();
        for mut batch in groups.into_values() {
            batch.instances.sort_by_key(|instance| instance.object);
            if batch.instances.len() <= max_instances {
                result.push(batch);
                continue;
            }
            for chunk in batch.instances.chunks(max_instances) {
                result.push(RenderBatch {
                    mesh: batch.mesh,
                    material: batch.material,
                    mirrored: false,
                    instances: chunk.to_vec(),
                });
            }
        }
        stats.batches = result.len();
        Ok((result, stats))
    }

    /// Build deterministic static mesh batches. Terrain and built-in cubes use separate paths.
    pub fn build(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        visible: impl Fn(u64) -> bool,
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        self.build_filtered(scene, camera, visible, max_instances, |_, _| true)
    }

    /// Build static mesh batches after conservative culling against a caller's
    /// OpenGL view frustum. Bounds come from the LOD selected for this frame.
    pub fn build_in_frustum(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        frustum: &crate::ViewFrustum,
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        self.build_in_frustum_with_stats(scene, camera, frustum, max_instances)
            .map(|(batches, _)| batches)
    }

    /// Build visible static batches and report the CPU frustum workload.
    pub fn build_in_frustum_with_stats(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        frustum: &crate::ViewFrustum,
        max_instances: usize,
    ) -> Result<(Vec<RenderBatch>, FrustumCullStats), String> {
        let mut stats = FrustumCullStats::default();
        if max_instances == 0 || !camera.iter().all(|value| value.is_finite()) {
            return Err("Invalid render batch settings".into());
        }
        let world = self.transforms.resolve(scene)?;
        let (candidates, indexed_objects) =
            self.visibility.candidates_resolved(scene, &world, frustum);
        stats.broadphase_candidates = candidates.len();
        stats.broadphase_rejected = indexed_objects.saturating_sub(candidates.len());
        let batches = self.build_filtered_with_world(
            scene,
            camera,
            candidates.iter().map(|&index| (index, world[index])),
            |_| true,
            max_instances,
            |mesh, world| {
                stats.tested_objects += 1;
                let visible = frustum.intersects_bounds(mesh.bounds(), world);
                if !visible {
                    stats.culled_objects += 1;
                }
                visible
            },
        )?;
        stats.visible_instances = batches.iter().map(|batch| batch.instances.len()).sum();
        stats.draw_batches = batches.len();
        Ok((batches, stats))
    }

    fn build_filtered(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        visible: impl Fn(u64) -> bool,
        max_instances: usize,
        bounds_visible: impl FnMut(&Mesh, Affine) -> bool,
    ) -> Result<Vec<RenderBatch>, String> {
        if max_instances == 0 || !camera.iter().all(|v| v.is_finite()) {
            return Err("Invalid render batch settings".into());
        }
        let world = self.transforms.resolve(scene)?;
        self.build_filtered_with_world(
            scene,
            camera,
            (0..scene.objects.len()).map(|index| (index, world[index])),
            visible,
            max_instances,
            bounds_visible,
        )
    }

    fn build_filtered_with_world(
        &mut self,
        scene: &Scene,
        camera: [f32; 3],
        objects: impl IntoIterator<Item = (usize, Affine)>,
        visible: impl Fn(u64) -> bool,
        max_instances: usize,
        mut bounds_visible: impl FnMut(&Mesh, Affine) -> bool,
    ) -> Result<Vec<RenderBatch>, String> {
        self.lod.begin_frame();
        // Avoid a linear asset search for every instance in content-heavy scenes.
        // Small scenes keep the inexpensive slice lookup.
        let assets = (scene.assets.len() > 8).then(|| {
            let mut by_id = HashMap::with_capacity(scene.assets.len());
            for asset in &scene.assets {
                by_id.entry(asset.id).or_insert(asset);
            }
            by_id
        });
        let terrain_meshes: HashSet<_> =
            scene.terrains.iter().map(|terrain| terrain.mesh).collect();
        let mut groups = BTreeMap::<(u64, Option<[u32; 9]>, bool), RenderBatch>::new();
        for (index, world) in objects {
            let object = &scene.objects[index];
            if !visible(object.id)
                || object
                    .mesh
                    .is_some_and(|mesh| terrain_meshes.contains(&mesh))
            {
                continue;
            }
            let Some(mesh) = self.lod.select(scene, object, world, camera) else {
                continue;
            };
            let asset = assets
                .as_ref()
                .map_or_else(|| scene.asset(mesh), |index| index.get(&mesh).copied())
                .or_else(|| {
                    let cube = gana_core::builtin_cube_asset();
                    (cube.id == mesh).then_some(cube)
                })
                .ok_or("Missing render batch mesh")?;
            if !bounds_visible(&asset.mesh, world) {
                continue;
            }
            if let Some(material) = object.material {
                material.validate()?;
            }
            let [a, b, c] = world.basis;
            let determinant = a[0] * (b[1] * c[2] - b[2] * c[1])
                - b[0] * (a[1] * c[2] - a[2] * c[1])
                + c[0] * (a[1] * b[2] - a[2] * b[1]);
            let mirrored = determinant < 0.;
            let key = (
                mesh,
                object.material.map(|m| m.all_factors().map(f32::to_bits)),
                mirrored,
            );
            let batch = groups.entry(key).or_insert_with(|| RenderBatch {
                mesh,
                material: object.material,
                mirrored,
                instances: Vec::new(),
            });
            batch.instances.push(RenderInstance {
                object: object.id,
                world,
            });
        }
        let mut result = Vec::new();
        for batch in groups.into_values() {
            if batch.instances.len() <= max_instances {
                result.push(batch);
                continue;
            }
            let mut instances = batch.instances.into_iter();
            while instances.len() > 0 {
                result.push(RenderBatch {
                    mesh: batch.mesh,
                    material: batch.material,
                    mirrored: batch.mirrored,
                    instances: instances.by_ref().take(max_instances).collect(),
                });
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Mesh, MeshAsset, SceneObject, Transform};

    #[test]
    fn render_transform_cache_tracks_edits_and_clears() {
        use gana_core::WorldTransformUpdate;
        let mut scene = Scene::default();
        let cube = gana_core::builtin_cube_asset().id;
        for (id, parent) in [(1, None), (2, Some(1))] {
            scene.objects.push(SceneObject {
                id,
                parent,
                mesh: Some(cube),
                material: None,
                name: format!("Object {id}"),
                transform: Transform::default(),
            });
        }
        let mut batcher = RenderBatcher::default();
        let collect = |batches: Vec<RenderBatch>| {
            batches
                .into_iter()
                .flat_map(|b| b.instances)
                .collect::<Vec<_>>()
        };
        batcher.build(&scene, [0.; 3], |_| true, 10).unwrap();
        assert_eq!(
            batcher.transforms.last_update(),
            WorldTransformUpdate::Rebuilt { objects: 2 }
        );
        scene.objects[0].name = "Renamed".into();
        batcher.build(&scene, [0.; 3], |_| true, 10).unwrap();
        assert_eq!(
            batcher.transforms.last_update(),
            WorldTransformUpdate::Cached
        );
        scene.objects[0].transform.position[0] = 5.;
        let instances = collect(batcher.build(&scene, [0.; 3], |_| true, 10).unwrap());
        assert_eq!(
            batcher.transforms.last_update(),
            WorldTransformUpdate::Incremental { recomposed: 2 }
        );
        assert!(instances
            .iter()
            .all(|instance| instance.world.translation[0] == 5.));
        let view = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        assert!(batcher
            .build_in_frustum(&scene, [0.; 3], &view, 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            batcher.transforms.last_update(),
            WorldTransformUpdate::Cached
        );
        batcher.clear();
        batcher.build(&scene, [0.; 3], |_| true, 10).unwrap();
        assert_eq!(
            batcher.transforms.last_update(),
            WorldTransformUpdate::Rebuilt { objects: 2 }
        );
    }

    #[test]
    fn content_heavy_batches_resolve_each_mesh_and_report_missing_assets() {
        let mut scene = Scene::default();
        let mut ids = Vec::new();
        for i in 0..12 {
            let mesh = Mesh::new(
                vec![[0., 0., 0.], [i as f32 + 1., 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap();
            let id = scene
                .add_asset(MeshAsset::new(format!("Mesh {i}"), mesh).unwrap())
                .unwrap();
            ids.push(id);
            scene.objects.push(SceneObject {
                id: i + 1,
                parent: None,
                mesh: Some(id),
                material: None,
                name: format!("Object {i}"),
                transform: Transform::default(),
            });
        }
        let mut batcher = RenderBatcher::default();
        let batches = batcher.build(&scene, [0.; 3], |_| true, 16).unwrap();
        assert_eq!(batches.len(), ids.len());
        assert!(batches.iter().all(|batch| ids.contains(&batch.mesh)));
        scene.objects[0].mesh = Some(u64::MAX);
        assert!(batcher.build(&scene, [0.; 3], |_| true, 16).is_err());
    }

    #[test]
    fn vegetation_sphere_rejection_matches_transformed_bounds() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[2., -1., 0.], [4., -1., 0.], [2., 3., 1.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let bounds = mesh.bounds();
        let mesh = scene
            .add_asset(MeshAsset::new("offset".into(), mesh).unwrap())
            .unwrap();
        let binding = VegetationRenderBinding {
            species: 1,
            mesh,
            material: None,
        };
        let frustum = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let instances: Vec<_> = (-30..=30)
            .map(|i| VegetationInstance {
                site: [i, 0],
                species: 1,
                position: [f64::from(i) * 0.5, 0., 0.],
                yaw_degrees: f64::from(i) * 37.,
                scale: 0.5 + f64::from(i % 3).abs(),
            })
            .collect();
        let expected: Vec<_> = instances
            .iter()
            .filter(|instance| {
                let transform = Transform {
                    position: instance.position.map(|v| v as f32),
                    rotation: [0., instance.yaw_degrees as f32, 0.],
                    scale: [instance.scale as f32; 3],
                };
                frustum.intersects_bounds(bounds, Affine::from_transform(&transform))
            })
            .map(|instance| {
                (u64::from(instance.site[0] as u32) << 32) | u64::from(instance.site[1] as u32)
            })
            .collect();
        let (batches, _) = RenderBatcher::default()
            .build_vegetation_in_frustum(&scene, &instances, &[binding], 100, &frustum)
            .unwrap();
        let mut actual: Vec<_> = batches
            .iter()
            .flat_map(|batch| batch.instances.iter().map(|instance| instance.object))
            .collect();
        let mut expected = expected;
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    #[ignore = "release-mode vegetation batch benchmark"]
    fn benchmark_dense_vegetation_batches() {
        use std::{hint::black_box, time::Instant};
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        let binding = VegetationRenderBinding {
            species: 1,
            mesh,
            material: None,
        };
        let instances: Vec<_> = (0..100_000)
            .map(|i| VegetationInstance {
                site: [i % 500, i / 500],
                species: 1,
                position: [
                    f64::from(i % 500) * 0.01 - 2.5,
                    0.,
                    f64::from(i / 500) * 0.01 - 1.,
                ],
                yaw_degrees: 45.,
                scale: 1.,
            })
            .collect();
        let frustum = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let mut batcher = RenderBatcher::default();
        let start = Instant::now();
        let mut visible = 0;
        for _ in 0..10 {
            let (_, stats) = black_box(
                batcher
                    .build_vegetation_in_frustum(
                        &scene,
                        black_box(&instances),
                        &[binding],
                        65535,
                        &frustum,
                    )
                    .unwrap(),
            );
            visible += stats.visible;
        }
        eprintln!("10 batches, {visible} visible: {:?}", start.elapsed());
    }
    #[test]
    fn vegetation_batches_are_stable_and_validate_bindings() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        let binding = VegetationRenderBinding {
            species: 1,
            mesh,
            material: None,
        };
        let items: Vec<_> = (-2..=2)
            .map(|x| VegetationInstance {
                site: [x, 0],
                species: 1,
                position: [x as f64, 2., 0.],
                yaw_degrees: 45.,
                scale: 1.,
            })
            .collect();
        let mut batcher = RenderBatcher::default();
        let batches = batcher
            .build_vegetation(&scene, &items, &[binding], 2)
            .unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches.iter().map(|b| b.instances.len()).sum::<usize>(), 5);
        let mut tracker = InstanceUploadTracker::default();
        assert_eq!(tracker.update(&batches).len(), 3);
        let reversed: Vec<_> = items.iter().rev().copied().collect();
        let reordered = batcher
            .build_vegetation(&scene, &reversed, &[binding], 2)
            .unwrap();
        assert!(tracker.update(&reordered).is_empty());
        assert!(batcher.build_vegetation(&scene, &items, &[], 2).is_err());
        assert!(batcher
            .build_vegetation(&scene, &[items[0], items[0]], &[binding], 2)
            .is_err());
        assert!(batcher
            .build_vegetation(&scene, &items, &[binding, binding], 2)
            .is_err());
    }

    #[test]
    fn vegetation_frustum_uses_transformed_bounds_and_validates_hidden_sites() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        let binding = VegetationRenderBinding {
            species: 1,
            mesh,
            material: None,
        };
        let instance = |site, x| VegetationInstance {
            site: [site, 0],
            species: 1,
            position: [x, 0., 0.],
            yaw_degrees: 0.,
            scale: 1.,
        };
        let frustum = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let mut batcher = RenderBatcher::default();
        let (batches, stats) = batcher
            .build_vegetation_in_frustum(
                &scene,
                &[instance(1, 0.), instance(2, 5.), instance(3, -1.5)],
                &[binding],
                8,
                &frustum,
            )
            .unwrap();
        assert_eq!(
            stats,
            VegetationCullStats {
                tested: 3,
                culled: 1,
                visible: 2,
                batches: 1
            }
        );
        assert_eq!(
            batches[0]
                .instances
                .iter()
                .map(|i| i.object >> 32)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert!(batcher
            .build_vegetation_in_frustum(
                &scene,
                &[instance(2, 5.), instance(2, 6.)],
                &[binding],
                8,
                &frustum,
            )
            .is_err());
    }

    #[test]
    fn emission_changes_instance_buffer_keys() {
        let mut batch = RenderBatch {
            mesh: 1,
            material: Some(Material::default()),
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::default(),
            }],
        };
        let mut tracker = InstanceUploadTracker::default();
        tracker.update(std::slice::from_ref(&batch));
        batch.material.as_mut().unwrap().emissive = [0.1, 0., 0.];
        let updates = tracker.update(&[batch]);
        assert!(updates
            .iter()
            .any(|u| matches!(u, InstanceBufferUpdate::Write { .. })));
        assert!(updates
            .iter()
            .any(|u| matches!(u, InstanceBufferUpdate::Remove(_))));
    }
    #[test]
    fn upload_tracker_reports_changed_ranges_and_removals() {
        let mut batches = vec![RenderBatch {
            mesh: 1,
            material: None,
            mirrored: false,
            instances: (0..4)
                .map(|object| RenderInstance {
                    object,
                    world: Affine::default(),
                })
                .collect(),
        }];
        let mut tracker = InstanceUploadTracker::default();
        let key = InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        assert_eq!(
            tracker.update(&batches),
            [InstanceBufferUpdate::Write {
                key,
                length: 4,
                ranges: std::iter::once(0..4).collect()
            }]
        );
        assert!(tracker.update(&batches).is_empty());
        batches[0].instances[1].world.translation[0] = 1.;
        batches[0].instances[3].world.translation[0] = 2.;
        assert_eq!(
            tracker.update(&batches),
            [InstanceBufferUpdate::Write {
                key,
                length: 4,
                ranges: vec![1..2, 3..4]
            }]
        );
        batches[0].instances.pop();
        assert_eq!(
            tracker.update(&batches),
            [InstanceBufferUpdate::Write {
                key,
                length: 3,
                ranges: vec![]
            }]
        );
        assert_eq!(tracker.update(&[]), [InstanceBufferUpdate::Remove(key)]);
    }

    #[test]
    fn staged_uploads_share_unchanged_snapshots_and_isolate_edits() {
        let mut batches = vec![RenderBatch {
            mesh: 1,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::default(),
            }],
        }];
        let mut tracker = InstanceUploadTracker::default();
        tracker.update(&batches);
        let key = *tracker.previous.keys().next().unwrap();
        let (updates, staged) = tracker.stage(&batches);
        assert!(updates.is_empty());
        assert!(Arc::ptr_eq(&tracker.previous[&key], &staged.previous[&key]));
        batches[0].instances[0].world.translation[0] = 3.;
        let (updates, changed) = tracker.stage(&batches);
        assert_eq!(updates.len(), 1);
        assert!(!Arc::ptr_eq(
            &tracker.previous[&key],
            &changed.previous[&key]
        ));
        assert_eq!(tracker.previous[&key][0].world.translation[0], 0.);
        tracker.invalidate_device_state();
        let (updates, rewritten) = tracker.stage(&batches);
        assert_eq!(updates.len(), 1);
        assert_eq!(rewritten.previous[&key][0].world.translation[0], 3.);
    }
    #[test]
    fn separates_mirrored_overrides_and_limits_batches() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        for n in 1..=4 {
            let mut transform = Transform::default();
            if n == 4 {
                transform.scale[0] = -1.;
            }
            scene.objects.push(SceneObject {
                id: n,
                parent: None,
                mesh: Some(id),
                material: None,
                name: n.to_string(),
                transform,
            });
        }
        let mut batcher = RenderBatcher::default();
        let batches = batcher.build(&scene, [0.; 3], |_| true, 2).unwrap();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches.iter().map(|b| b.instances.len()).sum::<usize>(), 4);
        assert!(batches.iter().any(|b| b.mirrored));
        assert_eq!(
            batcher
                .build(&scene, [0.; 3], |id| id == 1, 2)
                .unwrap()
                .len(),
            1
        );
        assert!(batcher.build(&scene, [0.; 3], |_| true, 0).is_err());
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn batch_keys_distinguish_interleaved_chunks_and_winding() {
        let batches: Vec<_> = [(1, false), (2, false), (1, true), (1, false)]
            .into_iter()
            .map(|(mesh, mirrored)| RenderBatch {
                mesh,
                mirrored,
                material: None,
                instances: Vec::new(),
            })
            .collect();
        let keys: Vec<_> = keyed_batches(&batches).map(|(key, _)| key).collect();
        assert_eq!(
            keys.iter().map(|key| key.chunk).collect::<Vec<_>>(),
            [0, 0, 0, 1]
        );
        assert_ne!(keys[0], keys[2]);
        let updates = InstanceUploadTracker::default().update(&batches);
        assert_eq!(updates.len(), keys.len());
    }
}
