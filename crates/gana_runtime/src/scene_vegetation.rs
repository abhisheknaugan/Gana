//! Scene-configured CPU vegetation streaming and render preparation.
use crate::{
    InstanceBufferUpdate, TerrainCollision, VegetationRenderCache, VegetationRenderFrame,
    VegetationStream, VegetationUpdate,
};
use gana_core::{Scene, VegetationSurface};

/// Bounds on CPU residency, generation and render batch size.
#[derive(Clone, Copy, Debug)]
pub struct SceneVegetationConfig {
    pub sites_per_chunk: i32,
    pub max_chunks: usize,
    pub loads_per_update: usize,
    pub instances_per_batch: usize,
}

impl Default for SceneVegetationConfig {
    fn default() -> Self {
        Self {
            sites_per_chunk: 16,
            max_chunks: 256,
            loads_per_update: 2,
            instances_per_batch: 65_535,
        }
    }
}

#[derive(Debug)]
pub struct SceneVegetationFrame {
    pub streaming: VegetationUpdate,
    pub rendering: VegetationRenderFrame,
}

/// Presentation batches with no device-specific upload history.
#[derive(Debug)]
pub struct SceneVegetationBatches {
    pub streaming: VegetationUpdate,
    pub batches: Vec<crate::RenderBatch>,
    pub culling: Option<crate::VegetationCullStats>,
}

/// Owns vegetation CPU state independently of the graphics device.
/// Call update at the desired presentation rate, outside fixed-step simulation.
pub struct SceneVegetation {
    stream: VegetationStream,
    render: VegetationRenderCache,
    config: SceneVegetationConfig,
    density: Option<std::sync::Arc<gana_core::VegetationDensityMap>>,
    // Sites and density stay in the original global grid across local shifts.
    origin: [f64; 3],
}

impl SceneVegetation {
    /// Construct a controller for a scene expressed in a rebased local frame.
    /// Placement remains anchored to the original world-space grid.
    pub fn from_scene_in_frame(
        scene: &Scene,
        config: SceneVegetationConfig,
        origin: [f64; 3],
    ) -> Result<Option<Self>, String> {
        if !origin.iter().all(|v| v.is_finite()) {
            return Err("Invalid vegetation origin".into());
        }
        let mut vegetation = Self::from_scene(scene, config)?;
        if let Some(vegetation) = &mut vegetation {
            vegetation.set_frame(origin);
        }
        Ok(vegetation)
    }

    pub(crate) fn origin(&self) -> [f64; 3] {
        self.origin
    }

    pub(crate) fn shifted_frame(&self, delta: [f32; 3]) -> Result<[f64; 3], String> {
        let next = std::array::from_fn(|i| self.origin[i] + f64::from(delta[i]));
        if !next.iter().all(|v| v.is_finite()) {
            return Err("Invalid vegetation origin shift".into());
        }
        Ok(next)
    }

    pub(crate) fn set_frame(&mut self, origin: [f64; 3]) {
        self.origin = origin;
    }

    fn world_observers(&self, observers: &[[f64; 2]]) -> Result<Vec<[f64; 2]>, String> {
        let world: Vec<_> = observers
            .iter()
            .map(|p| [p[0] + self.origin[0], p[1] + self.origin[2]])
            .collect();
        if !world.iter().flatten().all(|v| v.is_finite()) {
            return Err("Invalid vegetation observers".into());
        }
        Ok(world)
    }

    /// A scene without a vegetation profile needs no controller.
    pub fn from_scene(
        scene: &Scene,
        config: SceneVegetationConfig,
    ) -> Result<Option<Self>, String> {
        if !(1..=4096).contains(&config.loads_per_update) || config.instances_per_batch == 0 {
            return Err("Invalid scene vegetation budget".into());
        }
        scene.validate_vegetation_bindings()?;
        Ok(
            VegetationStream::from_scene(scene, config.sites_per_chunk, config.max_chunks)?.map(
                |stream| Self {
                    stream,
                    render: VegetationRenderCache::default(),
                    config,
                    density: scene.vegetation_density.clone(),
                    origin: [0.; 3],
                },
            ),
        )
    }

    pub fn stream(&self) -> &VegetationStream {
        &self.stream
    }

    /// Advance residency without building render batches. A caller can warm
    /// a separate capture controller without changing the live session.
    pub fn prepare_residency(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<VegetationUpdate, String> {
        self.update_stream(scene, terrain, observers, density)
    }

    /// Sample cached terrain, then prepare visible instances and upload requests.
    /// A failed render preparation can be retried without advancing upload history.
    pub fn update(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<SceneVegetationFrame, String> {
        let streaming = self.update_stream(scene, terrain, observers, density)?;
        let batches = self.build_batches(scene, observers)?;
        let rendering = self.render.prepare_batches(batches);
        Ok(SceneVegetationFrame {
            streaming,
            rendering,
        })
    }

    /// Prepare batches for an independently owned graphics consumer.
    pub fn update_batches(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<SceneVegetationBatches, String> {
        let streaming = self.update_stream(scene, terrain, observers, density)?;
        let batches = self.build_batches(scene, observers)?;
        Ok(SceneVegetationBatches {
            streaming,
            batches,
            culling: None,
        })
    }

    /// Prepare a single local-space view without changing device upload history.
    pub fn update_batches_in_frustum(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        frustum: &crate::ViewFrustum,
    ) -> Result<SceneVegetationBatches, String> {
        let streaming = self.update_stream(scene, terrain, observers, density)?;
        let world = self.world_observers(observers)?;
        let (batches, culling) = self.render.build_scene_in_frame_culled(
            &self.stream,
            scene,
            &world,
            self.origin,
            self.config.instances_per_batch,
            frustum,
        )?;
        Ok(SceneVegetationBatches {
            streaming,
            batches,
            culling: Some(culling),
        })
    }

    fn build_batches(
        &mut self,
        scene: &Scene,
        observers: &[[f64; 2]],
    ) -> Result<Vec<crate::RenderBatch>, String> {
        let world = self.world_observers(observers)?;
        self.render.build_scene_in_frame(
            &self.stream,
            scene,
            &world,
            self.origin,
            self.config.instances_per_batch,
        )
    }

    fn update_stream(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        mut density: impl FnMut(f64, f64) -> f64,
    ) -> Result<VegetationUpdate, String> {
        scene.validate_vegetation_bindings()?;
        let profile = self.stream.profile()?;
        if scene.vegetation_profile.as_ref() != Some(&profile) {
            return Err("Scene vegetation profile changed; rebuild the controller".into());
        }
        if profile.species().iter().any(|species| {
            !scene
                .vegetation_mesh_bindings
                .iter()
                .any(|binding| binding.species == species.id)
        }) {
            return Err("Missing scene vegetation mesh binding".into());
        }
        match (&self.density, &scene.vegetation_density) {
            (Some(old), Some(new)) if !std::sync::Arc::ptr_eq(old, new) => {
                match old.changed_bounds(new) {
                    Ok(Some([min, max])) => {
                        self.stream.invalidate_bounds(min, max)?;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        for [min, max] in [old.bounds(), new.bounds()] {
                            self.stream.invalidate_bounds(min, max)?;
                        }
                    }
                }
            }
            (None, Some(map)) | (Some(map), None) => {
                let [min, max] = map.bounds();
                self.stream.invalidate_bounds(min, max)?;
            }
            _ => {}
        }
        self.density = scene.vegetation_density.clone();
        let world = self.world_observers(observers)?;
        let origin = self.origin;
        let bounds = terrain.height_bounds();
        self.stream
            .update_budgeted(&world, self.config.loads_per_update, |x, z| {
                let Some([floor, ceiling]) = bounds else {
                    return Ok(None);
                };
                let (px, pz) = ((x - origin[0]) as f32, (z - origin[2]) as f32);
                if !px.is_finite() || !pz.is_finite() {
                    return Err("Vegetation coordinate exceeds terrain range".into());
                }
                Ok(terrain
                    .surface(px, pz, ceiling, floor)
                    .map(|(height, normal)| VegetationSurface {
                        height: f64::from(height) + origin[1],
                        normal: normal.map(f64::from),
                        density: density(x, z)
                            * scene
                                .vegetation_density
                                .as_ref()
                                .map_or(1., |map| map.scene_sample([x, z])),
                    }))
            })
    }

    /// Submit through a device. Failed submissions force a complete
    /// buffer resynchronization on the next call.
    pub fn update_and_submit(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        device: &mut impl crate::InstanceBufferDevice,
    ) -> Result<SceneVegetationFrame, String> {
        let streaming = self.update_stream(scene, terrain, observers, density)?;
        let batches = self.build_batches(scene, observers)?;
        let rendering = self.render.submit_batches(batches, |frame| {
            let packed = crate::pack_instance_updates(&frame.batches, &frame.uploads)?;
            crate::submit_instance_updates(device, &packed)
        })?;
        Ok(SceneVegetationFrame {
            streaming,
            rendering,
        })
    }

    /// Sample a persistent world-space density map for this update.
    pub fn update_density_map(
        &mut self,
        scene: &Scene,
        terrain: &TerrainCollision,
        observers: &[[f64; 2]],
        density: &gana_core::VegetationDensityMap,
    ) -> Result<SceneVegetationFrame, String> {
        // Placement coordinates are finite by construction.
        self.update(scene, terrain, observers, |x, z| {
            density.sample([x, z]).unwrap_or(0.)
        })
    }

    /// Paint a density map and evict only chunks affected by interpolation.
    pub fn paint_density(
        &mut self,
        density: &mut gana_core::VegetationDensityMap,
        center: [f64; 2],
        radius: f64,
        target: f64,
        strength: f64,
    ) -> Result<Vec<[i32; 2]>, String> {
        let Some([min, max]) = density.paint(center, radius, target, strength)? else {
            return Ok(Vec::new());
        };
        self.stream.invalidate_bounds(min, max)
    }

    /// Paint with bounded history and invalidate the affected resident chunks.
    pub fn paint_density_with_history(
        &mut self,
        history: &mut gana_core::VegetationDensityHistory,
        density: &mut gana_core::VegetationDensityMap,
        center: [f64; 2],
        radius: f64,
        target: f64,
        strength: f64,
    ) -> Result<Vec<[i32; 2]>, String> {
        self.invalidate_density_edit(history.paint(density, center, radius, target, strength)?)
    }

    pub fn undo_density(
        &mut self,
        history: &mut gana_core::VegetationDensityHistory,
        density: &mut gana_core::VegetationDensityMap,
    ) -> Result<Vec<[i32; 2]>, String> {
        self.invalidate_density_edit(history.undo(density)?)
    }

    pub fn redo_density(
        &mut self,
        history: &mut gana_core::VegetationDensityHistory,
        density: &mut gana_core::VegetationDensityMap,
    ) -> Result<Vec<[i32; 2]>, String> {
        self.invalidate_density_edit(history.redo(density)?)
    }

    fn invalidate_density_edit(
        &mut self,
        bounds: Option<[[f64; 2]; 2]>,
    ) -> Result<Vec<[i32; 2]>, String> {
        match bounds {
            Some([min, max]) => self.stream.invalidate_bounds(min, max),
            None => Ok(Vec::new()),
        }
    }

    pub fn invalidate_bounds(
        &mut self,
        min: [f64; 2],
        max: [f64; 2],
    ) -> Result<Vec<[i32; 2]>, String> {
        self.stream.invalidate_bounds(min, max)
    }

    pub fn invalidate_device_state(&mut self) {
        self.render.invalidate_device_state();
    }

    pub fn release_device(
        &mut self,
        device: &mut impl crate::InstanceBufferDevice,
    ) -> Result<(), String> {
        self.render.release_and_submit(device)
    }

    /// Return buffer removals to the graphics consumer.
    pub fn release(&mut self) -> Vec<InstanceBufferUpdate> {
        self.render.release()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        HeightField, Mesh, MeshAsset, SceneObject, TerrainAsset, Transform, VegetationLod,
        VegetationMeshBinding, VegetationProfile, VegetationSettings, VegetationSpecies,
    };

    fn scene() -> Scene {
        let mut scene = Scene::default();
        let field = HeightField::flat(65, 65, 1., 4.).unwrap();
        let terrain = scene
            .add_asset(MeshAsset::new("terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset {
            mesh: terrain,
            field,
        });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(terrain),
            material: None,
            name: "terrain".into(),
            transform: Transform::default(),
        });
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let tree = scene
            .add_asset(MeshAsset::new("tree".into(), mesh).unwrap())
            .unwrap();
        scene.vegetation_profile = Some(
            VegetationProfile::new(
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
                VegetationLod::new(5., 10., 20., 0.5, 3).unwrap(),
            )
            .unwrap(),
        );
        scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
            species: 1,
            mesh: tree,
        });
        scene
    }

    #[test]
    fn play_session_prepares_saved_vegetation_without_advancing_simulation() {
        let scene =
            gana_core::scene_io::decode(&gana_core::scene_io::encode(&scene()).unwrap()).unwrap();
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let first = session
            .prepare_vegetation(&[[0., 0.]], |_, _| 1.)
            .unwrap()
            .unwrap();
        assert!(!first.streaming.loaded.is_empty());
        assert!(first.streaming.loaded.len() <= SceneVegetationConfig::default().loads_per_update);
        assert!(!first.rendering.batches.is_empty());
        assert!(!first.rendering.uploads.is_empty());
        for _ in 0..10 {
            let frame = session
                .prepare_vegetation(&[[0., 0.]], |_, _| 1.)
                .unwrap()
                .unwrap();
            if frame.streaming.pending == 0 {
                break;
            }
        }
        let stable = session
            .prepare_vegetation(&[[0., 0.]], |_, _| 1.)
            .unwrap()
            .unwrap();
        assert_eq!(stable.streaming.pending, 0);
        assert!(stable.rendering.uploads.is_empty());
        assert!(!session.release_vegetation().is_empty());
        assert_eq!(session.character().position, [0.; 3]);
    }

    #[test]
    fn vegetation_rebase_keeps_sites_density_and_render_transforms_stable() {
        let mut scene = scene();
        let mut terrain = TerrainCollision::new(&scene).unwrap();
        let config = SceneVegetationConfig {
            loads_per_update: 256,
            ..Default::default()
        };
        let mut vegetation = SceneVegetation::from_scene(&scene, config)
            .unwrap()
            .unwrap();
        let first = vegetation
            .update(&scene, &terrain, &[[0., 0.]], |_, _| 1.)
            .unwrap();
        let instances = |frame: &VegetationRenderFrame| {
            let mut out: Vec<_> = frame
                .batches
                .iter()
                .flat_map(|b| b.instances.iter().map(|i| (i.object, i.world.translation)))
                .collect();
            out.sort_by_key(|i| i.0);
            out
        };
        let before = instances(&first.rendering);
        assert!(!before.is_empty());
        let delta = [5120., 5120., 0.];
        let frame = vegetation.shifted_frame(delta).unwrap();
        terrain.shift_origin(delta).unwrap();
        for object in &mut scene.objects {
            if object.parent.is_none() {
                object.transform.position =
                    std::array::from_fn(|i| object.transform.position[i] - delta[i]);
            }
        }
        vegetation.set_frame(frame);
        let shifted = vegetation
            .update(&scene, &terrain, &[[-5120., 0.]], |_, _| 1.)
            .unwrap();
        assert!(shifted.streaming.loaded.is_empty());
        let after = instances(&shifted.rendering);
        let local_terrain = TerrainCollision::new(&scene).unwrap();
        let mut independent =
            SceneVegetation::from_scene_in_frame(&scene, config, delta.map(f64::from))
                .unwrap()
                .unwrap();
        let residency = independent
            .prepare_residency(&scene, &local_terrain, &[[-5120., 0.]], |_, _| 1.)
            .unwrap();
        assert_eq!(residency.pending, 0);
        let independent_frame = independent
            .update(&scene, &local_terrain, &[[-5120., 0.]], |_, _| 1.)
            .unwrap();
        assert_eq!(after, instances(&independent_frame.rendering));
        assert!(SceneVegetation::from_scene_in_frame(&scene, config, [f64::NAN, 0., 0.],).is_err());
        assert_eq!(before.len(), after.len());
        for ((id, a), (other, b)) in before.iter().zip(&after) {
            assert_eq!(id, other);
            for i in 0..3 {
                assert!((a[i] - (b[i] + delta[i])).abs() < 0.001);
            }
        }
        vegetation
            .invalidate_bounds([-100000.; 2], [100000.; 2])
            .unwrap();
        let regenerated = vegetation
            .update(&scene, &terrain, &[[-5120., 0.]], |x, z| {
                assert!(x.abs() < 100. && z.abs() < 100.);
                1.
            })
            .unwrap();
        assert_eq!(after, instances(&regenerated.rendering));
        let mut session = crate::PlaySession::new(&self::scene(), [0.; 3]).unwrap();
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        session
            .rebase_origin(&mut origin, [5000., 5000., 0.])
            .unwrap();
        assert_eq!(session.vegetation_origin(), Some(origin.position()));
        assert!(!session
            .prepare_vegetation(&[[-5120., 0.]], |_, _| 1.)
            .unwrap()
            .unwrap()
            .rendering
            .batches
            .is_empty());
    }

    #[test]
    fn independent_batches_do_not_advance_device_history() {
        let scene = scene();
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let frame = session
            .prepare_vegetation_batches(&[[0., 0.]], |_, _| 1.)
            .unwrap()
            .unwrap();
        assert!(!frame.batches.is_empty());
        let mut device = crate::CpuInstanceDevice::new(1_000_000);
        session
            .submit_vegetation(&[[0., 0.]], |_, _| 1., &mut device)
            .unwrap();
        assert!(device.bytes() > 0);
    }

    #[test]
    fn device_recreation_reuploads_unchanged_vegetation() {
        let scene = scene();
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let mut old = crate::CpuInstanceDevice::new(1_000_000);
        session
            .submit_vegetation(&[[0., 0.]], |_, _| 1., &mut old)
            .unwrap();
        drop(old);
        session.invalidate_vegetation_device_state();
        let mut replacement = crate::CpuInstanceDevice::new(1_000_000);
        let frame = session
            .submit_vegetation(&[[0., 0.]], |_, _| 1., &mut replacement)
            .unwrap()
            .unwrap();
        assert_eq!(frame.rendering.uploads.len(), frame.rendering.batches.len());
        assert!(replacement.bytes() > 0);
    }

    #[test]
    fn play_session_submits_and_releases_device_buffers() {
        let scene = scene();
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let mut device = crate::CpuInstanceDevice::new(1_000_000);
        let first = session
            .submit_vegetation(&[[0., 0.]], |_, _| 1., &mut device)
            .unwrap()
            .unwrap();
        assert!(!first.rendering.uploads.is_empty());
        assert!(device.bytes() > 0);
        session.release_vegetation_device(&mut device).unwrap();
        assert_eq!(device.bytes(), 0);
        session
            .submit_vegetation(&[[0., 0.]], |_, _| 1., &mut device)
            .unwrap();
        assert!(device.bytes() > 0);
    }

    #[test]
    fn device_failure_retries_scene_uploads() {
        let scene = scene();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let config = SceneVegetationConfig {
            loads_per_update: 32,
            ..Default::default()
        };
        let mut vegetation = SceneVegetation::from_scene(&scene, config)
            .unwrap()
            .unwrap();
        let mut failed = crate::CpuInstanceDevice::new(0);
        assert!(vegetation
            .update_and_submit(&scene, &terrain, &[[0., 0.]], |_, _| 1., &mut failed)
            .is_err());
        let mut device = crate::CpuInstanceDevice::new(1_000_000);
        let recovered = vegetation
            .update_and_submit(&scene, &terrain, &[[0., 0.]], |_, _| 1., &mut device)
            .unwrap();
        assert!(device.bytes() > 0);
        assert!(!recovered.rendering.uploads.is_empty());
        let stable = vegetation
            .update_and_submit(&scene, &terrain, &[[0., 0.]], |_, _| 1., &mut device)
            .unwrap();
        assert!(stable.rendering.uploads.is_empty());
    }

    #[test]
    fn saved_density_changes_invalidate_resident_scene_chunks() {
        let mut scene = scene();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut vegetation = SceneVegetation::from_scene(
            &scene,
            SceneVegetationConfig {
                loads_per_update: 256,
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let count = |frame: SceneVegetationBatches| {
            frame
                .batches
                .iter()
                .map(|b| b.instances.len())
                .sum::<usize>()
        };
        let update = |vegetation: &mut SceneVegetation, scene: &Scene| {
            vegetation
                .update_batches(scene, &terrain, &[[0., 0.]], |_, _| 1.)
                .unwrap()
        };
        assert!(count(update(&mut vegetation, &scene)) > 0);
        scene.vegetation_density = Some(std::sync::Arc::new(
            gana_core::VegetationDensityMap::new([-100., -100.], 100., 3, 3, vec![0; 9]).unwrap(),
        ));
        assert_eq!(count(update(&mut vegetation, &scene)), 0);
        let saved = scene.vegetation_density.take();
        assert!(count(update(&mut vegetation, &scene)) > 0);
        scene.vegetation_density = saved;
        assert_eq!(count(update(&mut vegetation, &scene)), 0);
    }

    #[test]
    fn density_paint_invalidates_and_regenerates_scene_vegetation() {
        let scene = scene();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let config = SceneVegetationConfig {
            loads_per_update: 32,
            ..Default::default()
        };
        let mut vegetation = SceneVegetation::from_scene(&scene, config)
            .unwrap()
            .unwrap();
        let mut density =
            gana_core::VegetationDensityMap::new([-32., -32.], 1., 65, 65, vec![255; 65 * 65])
                .unwrap();
        let first = vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        assert!(!first.rendering.batches.is_empty());
        let invalidated = vegetation
            .paint_density(&mut density, [0., 0.], 6., 0., 1.)
            .unwrap();
        assert!(!invalidated.is_empty());
        let after = vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        assert!(!after.streaming.loaded.is_empty());
        assert!(
            after
                .rendering
                .batches
                .iter()
                .map(|b| b.instances.len())
                .sum::<usize>()
                < first
                    .rendering
                    .batches
                    .iter()
                    .map(|b| b.instances.len())
                    .sum::<usize>()
        );
    }

    #[test]
    fn density_undo_redo_regenerates_the_same_placements() {
        let scene = scene();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let config = SceneVegetationConfig {
            loads_per_update: 32,
            ..Default::default()
        };
        let mut vegetation = SceneVegetation::from_scene(&scene, config)
            .unwrap()
            .unwrap();
        let mut density =
            gana_core::VegetationDensityMap::new([-32., -32.], 1., 65, 65, vec![255; 65 * 65])
                .unwrap();
        let mut history = gana_core::VegetationDensityHistory::new(8, 4096).unwrap();
        vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        let initial = vegetation.stream().chunks().clone();
        assert!(!vegetation
            .paint_density_with_history(&mut history, &mut density, [0., 0.], 6., 0., 1.)
            .unwrap()
            .is_empty());
        vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        let painted = vegetation.stream().chunks().clone();
        assert_ne!(initial, painted);
        assert!(!vegetation
            .undo_density(&mut history, &mut density)
            .unwrap()
            .is_empty());
        vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        assert_eq!(vegetation.stream().chunks(), &initial);
        assert!(!vegetation
            .redo_density(&mut history, &mut density)
            .unwrap()
            .is_empty());
        vegetation
            .update_density_map(&scene, &terrain, &[[0., 0.]], &density)
            .unwrap();
        assert_eq!(vegetation.stream().chunks(), &painted);
    }

    #[test]
    fn missing_bindings_and_invalid_budgets_are_reported() {
        let mut scene = scene();
        let config = SceneVegetationConfig {
            loads_per_update: 0,
            ..Default::default()
        };
        assert!(SceneVegetation::from_scene(&scene, config).is_err());
        scene.vegetation_mesh_bindings.clear();
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        assert!(session.prepare_vegetation(&[[0., 0.]], |_, _| 1.).is_err());
        let mut empty = crate::PlaySession::new(&Scene::default(), [0.; 3]).unwrap();
        assert!(empty
            .prepare_vegetation(&[[0., 0.]], |_, _| 1.)
            .unwrap()
            .is_none());
    }
}
