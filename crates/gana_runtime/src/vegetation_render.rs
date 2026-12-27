//! CPU preparation of vegetation batches and incremental upload requests.
use crate::{
    InstanceBufferUpdate, InstanceUploadTracker, RenderBatch, RenderBatcher,
    VegetationRenderBinding, VegetationStream,
};
use gana_core::Scene;
use std::sync::Arc;

/// Render batches and the buffer changes required to display them.
#[derive(Debug)]
pub struct VegetationRenderFrame {
    pub batches: Vec<RenderBatch>,
    pub uploads: Vec<InstanceBufferUpdate>,
}

/// Maintains a separate upload history for vegetation. Consumers must keep
/// these buffers in a separate namespace from ordinary scene batches.
#[derive(Default)]
pub struct VegetationRenderCache {
    batcher: RenderBatcher,
    uploads: InstanceUploadTracker,
    culled: Option<CachedCulledBatches>,
}

struct CachedCulledBatches {
    revision: Arc<()>,
    observers: Vec<[f64; 2]>,
    origin: [f64; 3],
    frustum: crate::ViewFrustum,
    max_instances: usize,
    bindings: Vec<(u32, u64, [[u32; 3]; 2])>,
    batches: Option<Vec<RenderBatch>>,
    stats: crate::VegetationCullStats,
}

// This is an optional CPU cache budget. Larger views still build and render.
const MAX_CULLED_CACHE_BYTES: usize = 64 * 1024 * 1024;

fn cacheable_batches(batches: &[RenderBatch]) -> bool {
    batches
        .iter()
        .try_fold(0usize, |bytes, batch| {
            bytes.checked_add(
                batch
                    .instances
                    .len()
                    .checked_mul(std::mem::size_of::<crate::RenderInstance>())?,
            )
        })
        .is_some_and(|bytes| bytes <= MAX_CULLED_CACHE_BYTES)
}

impl VegetationRenderCache {
    pub(crate) fn build_scene_in_frame_culled(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        world_observers: &[[f64; 2]],
        origin: [f64; 3],
        max_instances: usize,
        frustum: &crate::ViewFrustum,
    ) -> Result<(Vec<RenderBatch>, crate::VegetationCullStats), String> {
        scene.validate_vegetation_bindings()?;
        let binding_key: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| {
                let bounds = scene
                    .asset(binding.mesh)
                    .ok_or("Invalid vegetation render binding")?
                    .mesh
                    .bounds();
                Ok((
                    binding.species,
                    binding.mesh,
                    bounds.map(|point| point.map(f32::to_bits)),
                ))
            })
            .collect::<Result<_, String>>()?;
        let same_view = self.culled.as_ref().is_some_and(|cache| {
            Arc::ptr_eq(&cache.revision, stream.revision())
                && cache.observers == world_observers
                && cache.origin == origin
                && cache.frustum == *frustum
                && cache.max_instances == max_instances
                && cache.bindings == binding_key
        });
        if same_view {
            if let Some(cache) = &self.culled {
                if let Some(batches) = &cache.batches {
                    return Ok((batches.clone(), cache.stats));
                }
            }
        }
        let bindings: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| VegetationRenderBinding {
                species: binding.species,
                mesh: binding.mesh,
                material: None,
            })
            .collect();
        let mut instances = stream.visible(world_observers)?;
        for instance in &mut instances {
            instance.position = std::array::from_fn(|i| instance.position[i] - origin[i]);
        }
        let (batches, stats) = self.batcher.build_vegetation_in_frustum(
            scene,
            &instances,
            &bindings,
            max_instances,
            frustum,
        )?;
        self.culled = Some(CachedCulledBatches {
            revision: stream.revision().clone(),
            observers: world_observers.to_vec(),
            origin,
            frustum: *frustum,
            max_instances,
            bindings: binding_key,
            // Avoid copying batches for views that change every frame.
            batches: (same_view && cacheable_batches(&batches)).then(|| batches.clone()),
            stats,
        });
        Ok((batches, stats))
    }

    /// Build local render transforms from globally stable vegetation sites.
    pub(crate) fn build_scene_in_frame(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        world_observers: &[[f64; 2]],
        origin: [f64; 3],
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        scene.validate_vegetation_bindings()?;
        let bindings: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| VegetationRenderBinding {
                species: binding.species,
                mesh: binding.mesh,
                material: None,
            })
            .collect();
        let mut instances = stream.visible(world_observers)?;
        for instance in &mut instances {
            instance.position = std::array::from_fn(|i| instance.position[i] - origin[i]);
        }
        self.batcher
            .build_vegetation(scene, &instances, &bindings, max_instances)
    }

    pub(crate) fn prepare_batches(&mut self, batches: Vec<RenderBatch>) -> VegetationRenderFrame {
        let uploads = self.uploads.update(&batches);
        VegetationRenderFrame { batches, uploads }
    }

    pub(crate) fn submit_batches(
        &mut self,
        batches: Vec<RenderBatch>,
        submit: impl FnOnce(&VegetationRenderFrame) -> Result<(), String>,
    ) -> Result<VegetationRenderFrame, String> {
        let (uploads, next) = self.uploads.stage(&batches);
        let frame = VegetationRenderFrame { batches, uploads };
        if let Err(error) = submit(&frame) {
            self.uploads.mark_unknown(&next);
            return Err(error);
        }
        self.uploads = next;
        Ok(frame)
    }

    /// Prepare visible placements. Validation failures preserve upload history.
    pub fn prepare(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        observers: &[[f64; 2]],
        bindings: &[VegetationRenderBinding],
        max_instances: usize,
    ) -> Result<VegetationRenderFrame, String> {
        let visible = stream.visible(observers)?;
        let batches = self
            .batcher
            .build_vegetation(scene, &visible, bindings, max_instances)?;
        let uploads = self.uploads.update(&batches);
        Ok(VegetationRenderFrame { batches, uploads })
    }

    /// Submit a prepared frame through a fallible graphics consumer. If it
    /// fails after partial writes, the next frame rewrites all live buffers
    /// and removes stale keys from both the previous and attempted frames.
    pub fn prepare_and_submit(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        observers: &[[f64; 2]],
        bindings: &[VegetationRenderBinding],
        max_instances: usize,
        submit: impl FnOnce(&VegetationRenderFrame) -> Result<(), String>,
    ) -> Result<VegetationRenderFrame, String> {
        let visible = stream.visible(observers)?;
        let batches = self
            .batcher
            .build_vegetation(scene, &visible, bindings, max_instances)?;
        let (uploads, next) = self.uploads.stage(&batches);
        let frame = VegetationRenderFrame { batches, uploads };
        if let Err(error) = submit(&frame) {
            self.uploads.mark_unknown(&next);
            return Err(error);
        }
        self.uploads = next;
        Ok(frame)
    }

    /// Build scene batches without changing the upload history of any device.
    pub fn build_scene_batches(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        observers: &[[f64; 2]],
        max_instances: usize,
    ) -> Result<Vec<RenderBatch>, String> {
        scene.validate_vegetation_bindings()?;
        let bindings: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| VegetationRenderBinding {
                species: binding.species,
                mesh: binding.mesh,
                material: None,
            })
            .collect();
        self.batcher
            .build_vegetation(scene, &stream.visible(observers)?, &bindings, max_instances)
    }

    pub fn prepare_scene(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        observers: &[[f64; 2]],
        max_instances: usize,
    ) -> Result<VegetationRenderFrame, String> {
        scene.validate_vegetation_bindings()?;
        let bindings: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| VegetationRenderBinding {
                species: binding.species,
                mesh: binding.mesh,
                material: None,
            })
            .collect();
        self.prepare(stream, scene, observers, &bindings, max_instances)
    }

    /// Submit using saved species bindings and commit history on success.
    pub fn prepare_scene_and_submit(
        &mut self,
        stream: &VegetationStream,
        scene: &Scene,
        observers: &[[f64; 2]],
        max_instances: usize,
        submit: impl FnOnce(&VegetationRenderFrame) -> Result<(), String>,
    ) -> Result<VegetationRenderFrame, String> {
        scene.validate_vegetation_bindings()?;
        let bindings: Vec<_> = scene
            .vegetation_mesh_bindings
            .iter()
            .map(|binding| VegetationRenderBinding {
                species: binding.species,
                mesh: binding.mesh,
                material: None,
            })
            .collect();
        self.prepare_and_submit(stream, scene, observers, &bindings, max_instances, submit)
    }

    /// Call after device loss or replacement. Release the old device first
    /// when it remains usable.
    pub fn invalidate_device_state(&mut self) {
        self.uploads.invalidate_device_state();
    }

    /// Release buffers through a device. Failed removals remain tracked
    /// so a later release can retry them.
    pub fn release_and_submit(
        &mut self,
        device: &mut impl crate::InstanceBufferDevice,
    ) -> Result<(), String> {
        let (updates, next) = self.uploads.stage(&[]);
        let packed = crate::pack_instance_updates(&[], &updates)?;
        if let Err(error) = crate::submit_instance_updates(device, &packed) {
            self.uploads.mark_unknown(&next);
            return Err(error);
        }
        self.uploads = next;
        Ok(())
    }

    /// Release all tracked buffers. Submit these removals before discarding
    /// the cache when the graphics device remains alive.
    pub fn release(&mut self) -> Vec<InstanceBufferUpdate> {
        self.uploads.update(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        Mesh, MeshAsset, VegetationLod, VegetationSettings, VegetationSpecies, VegetationSurface,
    };

    #[test]
    fn culled_cache_tracks_stream_view_and_bindings() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("tree".into(), mesh).unwrap())
            .unwrap();
        let mut stream = VegetationStream::new(
            VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [1., 1.],
            }],
            VegetationLod::new(3., 6., 9., 0.4, 3).unwrap(),
            4,
            8,
        )
        .unwrap();
        scene.vegetation_profile = Some(stream.profile().unwrap());
        scene
            .vegetation_mesh_bindings
            .push(gana_core::VegetationMeshBinding { species: 1, mesh });
        stream
            .update(&[[0., 0.]], |_, _| {
                Ok(Some(VegetationSurface {
                    height: 0.,
                    normal: [0., 1., 0.],
                    density: 1.,
                }))
            })
            .unwrap();
        let frustum = crate::ViewFrustum::from_view_projection([
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let mut cache = VegetationRenderCache::default();
        for _ in 0..3 {
            cache
                .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], [0.; 3], 100, &frustum)
                .unwrap();
        }
        assert!(cache.culled.as_ref().unwrap().batches.is_some());
        let moved_frustum = crate::ViewFrustum::from_view_projection([
            2., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ])
        .unwrap();
        let (changed, stats) = cache
            .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], [0.; 3], 100, &moved_frustum)
            .unwrap();
        let (fresh, expected) = VegetationRenderCache::default()
            .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], [0.; 3], 100, &moved_frustum)
            .unwrap();
        assert!(cache.culled.as_ref().unwrap().batches.is_none());
        assert_eq!(stats, expected);
        assert_eq!(
            changed
                .iter()
                .flat_map(|b| &b.instances)
                .collect::<Vec<_>>(),
            fresh.iter().flat_map(|b| &b.instances).collect::<Vec<_>>()
        );
        let chunk = *stream.chunks().keys().next().unwrap();
        stream.invalidate(chunk);
        for origin in [[0.; 3], [1., 0., 0.]] {
            let (cached, stats) = cache
                .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], origin, 100, &frustum)
                .unwrap();
            assert!(cache.culled.as_ref().unwrap().batches.is_none());
            let (fresh, expected) = VegetationRenderCache::default()
                .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], origin, 100, &frustum)
                .unwrap();
            assert_eq!(stats, expected);
            assert_eq!(
                cached.iter().flat_map(|b| &b.instances).collect::<Vec<_>>(),
                fresh.iter().flat_map(|b| &b.instances).collect::<Vec<_>>()
            );
        }
        scene.vegetation_mesh_bindings[0].mesh = u64::MAX;
        assert!(cache
            .build_scene_in_frame_culled(&stream, &scene, &[[0., 0.]], [0.; 3], 100, &frustum)
            .is_err());
    }

    #[test]
    fn prepares_incremental_frames_without_advancing_on_error() {
        let mut scene = Scene::default();
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("mesh".into(), mesh).unwrap())
            .unwrap();
        let bindings = [VegetationRenderBinding {
            species: 1,
            mesh,
            material: None,
        }];
        let mut stream = VegetationStream::new(
            VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [1., 1.],
            }],
            VegetationLod::new(3., 6., 9., 0.4, 3).unwrap(),
            4,
            8,
        )
        .unwrap();
        stream
            .update(&[[0., 0.]], |_, _| {
                Ok(Some(VegetationSurface {
                    height: 0.,
                    normal: [0., 1., 0.],
                    density: 1.,
                }))
            })
            .unwrap();
        let mut cache = VegetationRenderCache::default();
        let first = cache
            .prepare(&stream, &scene, &[[0., 0.]], &bindings, 2)
            .unwrap();
        assert!(!first.batches.is_empty() && !first.uploads.is_empty());
        assert!(cache.prepare(&stream, &scene, &[[0., 0.]], &[], 2).is_err());
        let same = cache
            .prepare(&stream, &scene, &[[0., 0.]], &bindings, 2)
            .unwrap();
        assert!(same.uploads.is_empty());
        scene.vegetation_profile = Some(stream.profile().unwrap());
        scene
            .vegetation_mesh_bindings
            .push(gana_core::VegetationMeshBinding { species: 1, mesh });
        let from_scene = cache
            .prepare_scene(&stream, &scene, &[[0., 0.]], 2)
            .unwrap();
        assert!(from_scene.uploads.is_empty());
        scene
            .vegetation_mesh_bindings
            .push(scene.vegetation_mesh_bindings[0]);
        assert!(cache
            .prepare_scene(&stream, &scene, &[[0., 0.]], 2)
            .is_err());
        scene.vegetation_mesh_bindings.pop();
        let failed = cache.prepare_and_submit(&stream, &scene, &[[0., 0.]], &bindings, 1, |_| {
            Err("partial upload".into())
        });
        assert!(failed.is_err());
        let recovered = cache
            .prepare_and_submit(&stream, &scene, &[[0., 0.]], &bindings, 2, |frame| {
                assert!(frame
                    .uploads
                    .iter()
                    .any(|u| matches!(u, InstanceBufferUpdate::Remove(_))));
                let writes = frame
                    .uploads
                    .iter()
                    .filter(|u| matches!(u, InstanceBufferUpdate::Write { .. }))
                    .count();
                assert_eq!(writes, frame.batches.len());
                Ok(())
            })
            .unwrap();
        assert!(!recovered.uploads.is_empty());
        assert!(cache
            .prepare(&stream, &scene, &[[0., 0.]], &bindings, 2)
            .unwrap()
            .uploads
            .is_empty());
        let removed = cache.release();
        assert_eq!(removed.len(), first.batches.len());
        assert!(removed
            .iter()
            .all(|u| matches!(u, InstanceBufferUpdate::Remove(_))));
        assert!(cache.release().is_empty());
        assert!(!cache
            .prepare(&stream, &scene, &[[0., 0.]], &bindings, 2)
            .unwrap()
            .uploads
            .is_empty());
    }
}
