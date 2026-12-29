//! OpenGL presentation for visible static scene mesh batches.
use crate::{
    FrustumCullStats, GlDrawApi, GlDrawStats, GlInstanceApi, GlInstanceDevice, GlInstancedDraw,
    GlMeshDevice, GlMipTextureDevice, GlTextureDevice, InstancePresentation, MaterialFrame,
    MeshSyncStats, RenderBatch, RenderBatcher, RenderSurface, SceneMeshCache, SurfaceMipStream,
    SurfaceTextureSet, TextureProjection, ViewFrustum,
};
use gana_core::{Mesh, Scene};

/// GPU payload sizes owned by the static scene renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlSceneMemory {
    pub mesh_bytes: usize,
    pub instance_bytes: usize,
    pub resident_meshes: usize,
}

/// Controls GPU mesh eviction as visibility changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlSceneMeshRetention {
    #[default]
    SceneAssets,
    /// Keep only meshes used by the current draw plan. This can increase uploads
    /// when objects move repeatedly across the visibility boundary.
    VisibleBatches,
}

/// Results and memory after one visible scene batch has been submitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlSceneFrame {
    pub meshes: MeshSyncStats,
    pub draws: GlDrawStats,
    pub memory: GlSceneMemory,
}

/// CPU visibility and GPU submission results for one static scene frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlCulledSceneFrame {
    pub culling: FrustumCullStats,
    pub scene: GlSceneFrame,
}

/// State transitions requested by the ordered renderer. Restore must reinstate
/// the caller's saved blend and depth state, including after an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlScenePass {
    Opaque,
    Transparent,
    Restore,
}

/// Shared camera frame used to cull and draw one runtime scene view.
#[derive(Clone, Copy, Debug)]
pub struct GlSceneView {
    pub max_instances: usize,
    pub material_frame: MaterialFrame,
}

/// Matching terrain and material cameras for a world frame.
pub struct GlWorldView<'a> {
    pub terrain: crate::WorldTerrainView,
    pub material: &'a MaterialFrame,
}

/// Camera, lighting and HLOD selection for one world frame.
pub struct GlHlodWorldView<'a> {
    pub terrain: crate::WorldTerrainView,
    pub selection: &'a crate::HlodSelection,
    pub material: &'a MaterialFrame,
}

/// Matching camera and material inputs for an ordered world frame.
pub struct GlOrderedWorldView<'a> {
    pub terrain: crate::WorldTerrainView,
    pub forward: [f32; 3],
    pub material: &'a MaterialFrame,
}

fn validate_world_camera(
    view: crate::WorldTerrainView,
    frame: &MaterialFrame,
) -> Result<(), String> {
    frame.validate()?;
    if view.view_projection != frame.view_projection || view.camera != frame.eye {
        return Err("World terrain and material cameras must match".into());
    }
    Ok(())
}

/// The caller supplies projected UV tile sizes and installs stream uploads
/// before rendering. Missing fine uploads fall back to an uploaded coarser mip.
pub struct GlStreamedSurfaceBindings<'a> {
    pub device: &'a GlMipTextureDevice,
    pub stream: &'a SurfaceMipStream,
    pub projected_pixels: &'a mut dyn FnMut(&Mesh, RenderSurface) -> [f32; 2],
}

/// Coordinated GPU mip storage and the projection used to request its levels.
pub struct GlProjectedSurfaceBindings<'a> {
    pub textures: &'a crate::GlSurfaceMipStream,
    pub projection: &'a TextureProjection,
}

/// Scene virtual textures and the caller's GPU atlas binding operation.
/// The callback binds the requested texture's current page table and physical
/// atlas, then returns the atlas column count. It must fail if not ready.
pub struct GlVirtualSurfaceBindings<'a> {
    pub textures: &'a mut GlTextureDevice,
    pub scene_textures: &'a crate::SceneVirtualTextures,
    pub bind_atlas: &'a mut dyn FnMut(u64, crate::VirtualMaterialMap) -> Result<u32, String>,
}

/// Camera and optional HLOD selection for a virtual-textured world frame.
pub struct GlVirtualWorldView<'a> {
    pub terrain: crate::WorldTerrainView,
    pub material: &'a MaterialFrame,
    pub selection: Option<&'a crate::HlodSelection>,
    /// None reuses the current residency, for example in a shadow pass.
    pub viewport: Option<[u32; 2]>,
}

pub struct GlWorldVirtualBindings<'a> {
    pub textures: &'a mut GlTextureDevice,
    pub virtual_textures: &'a mut crate::GlSceneVirtualTextures,
}

struct SceneDrawSelection<'a> {
    batches: &'a [RenderBatch],
    transparent: Option<bool>,
}

/// Per-frame limits for world texture projection and mip uploads.
#[derive(Clone, Copy, Debug)]
pub struct GlWorldMipLimits {
    pub viewport: [u32; 2],
    pub max_triangles: usize,
    pub max_uploads: usize,
    pub max_upload_bytes: usize,
}

/// Controls whether the world renderer may release textures outside its plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlWorldMipRetention {
    #[default]
    Keep,
    /// The world plan is the complete set of consumers of this stream.
    VisibleExclusive,
}

/// Persistent texture resources used when preparing an ordered world frame.
pub struct GlWorldMipStreaming<'a> {
    pub textures: &'a mut crate::GlSurfaceMipStream,
    pub projection: &'a mut TextureProjection,
    pub limits: GlWorldMipLimits,
    /// Optional provider for file-backed or otherwise shared mip sources.
    pub sources: Option<&'a mut GlWorldMipSourceResolver<'a>>,
    pub retention: GlWorldMipRetention,
}

pub type GlWorldMipSourceResolver<'a> = dyn FnMut(
        crate::SurfaceTextureKey,
        &gana_core::Texture,
    ) -> Result<std::sync::Arc<dyn gana_core::TextureMipSource>, String>
    + 'a;

fn render_passes(
    mut state: impl FnMut(GlScenePass) -> Result<(), String>,
    mut draw: impl FnMut(bool) -> Result<GlSceneFrame, String>,
) -> Result<(GlSceneFrame, GlSceneFrame), String> {
    let result = (|| {
        state(GlScenePass::Opaque)?;
        let opaque = draw(false)?;
        state(GlScenePass::Transparent)?;
        let transparent = draw(true)?;
        Ok((opaque, transparent))
    })();
    let restore = state(GlScenePass::Restore);
    match (result, restore) {
        (Err(error), Err(restore)) => Err(format!(
            "{error}\nScene state restoration failed: {restore}"
        )),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(frames), Ok(())) => Ok(frames),
    }
}

fn finish_surface_render<T>(
    result: Result<T, String>,
    cleanup: Result<(), String>,
) -> Result<T, String> {
    match (result, cleanup) {
        (Err(error), Err(cleanup)) => Err(format!("{error}\nSurface cleanup failed: {cleanup}")),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(frame), Ok(())) => Ok(frame),
    }
}

// Material overrides change factors only, so a mesh's used slots determine
// its texture set across all batches and both ordered passes.
pub(crate) fn prepare_scene_textures<'a>(
    scene: &'a Scene,
    batches: impl Iterator<Item = &'a RenderBatch>,
    textures: &mut GlTextureDevice,
    depth: bool,
) -> Result<crate::GlTexturePins, String> {
    prepare_scene_textures_with(scene, batches, textures, depth, |_, _, surface| {
        if depth {
            surface.depth_textures()
        } else {
            surface
        }
    })
}

fn prepare_scene_textures_with<'a>(
    scene: &'a Scene,
    batches: impl Iterator<Item = &'a RenderBatch>,
    textures: &mut GlTextureDevice,
    depth: bool,
    mut filter: impl FnMut(u64, u32, RenderSurface) -> RenderSurface,
) -> Result<crate::GlTexturePins, String> {
    // Overrides change opacity while retaining source texture references.
    // An opaque override needs every slot, even a blended source slot.
    let mut ids = std::collections::BTreeMap::<u64, (bool, bool)>::new();
    for batch in batches.filter(|b| !b.instances.is_empty()) {
        if depth && batch.material.is_some_and(|m| m.base_color[3] < 1.) {
            continue;
        }
        let flags = ids.entry(batch.mesh).or_default();
        if depth && batch.material.is_some() {
            flags.0 = true;
        } else {
            flags.1 = true;
        }
    }
    let assets: std::collections::BTreeMap<_, _> =
        scene.assets.iter().map(|a| (a.id, &a.mesh)).collect();
    let mut images = Vec::new();
    for (id, (all_slots, source_slots)) in ids {
        let mesh = assets
            .get(&id)
            .copied()
            .or_else(|| {
                let cube = gana_core::builtin_cube_asset();
                (cube.id == id).then_some(&cube.mesh)
            })
            .ok_or("Missing scene mesh source")?;
        for &slot in mesh.used_material_slots() {
            if depth
                && !all_slots
                && source_slots
                && crate::render_order::transparent_range(id, mesh, Some(slot), None)
            {
                continue;
            }
            let surface = filter(
                id,
                slot,
                crate::resolve_render_surface(mesh, Some(slot), None),
            );
            images.extend(SurfaceTextureSet::images(mesh, surface)?);
        }
    }
    textures.prepare_scoped_textures(images)
}

fn virtual_fallback_surface(
    textures: &crate::SceneVirtualTextures,
    mesh: u64,
    slot: Option<u32>,
    mut surface: RenderSurface,
    depth: bool,
) -> RenderSurface {
    use crate::VirtualMaterialMap as Map;
    if depth {
        surface = surface.depth_textures();
    }
    if let Some(slot) = slot {
        let virtual_channel = |channel| textures.texture(mesh, slot, channel).is_some();
        if virtual_channel(Map::BaseColor) {
            surface.base = None;
        }
        if virtual_channel(Map::Normal) {
            surface.normal = None;
        }
        if virtual_channel(Map::MetallicRoughness) {
            surface.metallic_roughness = None;
        }
        if virtual_channel(Map::Emissive) {
            surface.extra.emissive = None;
        }
        if virtual_channel(Map::Occlusion) {
            surface.extra.occlusion = None;
        }
    }
    surface
}

fn record_ordered_uploads(
    mut frames: (GlSceneFrame, GlSceneFrame),
    plan: &crate::RenderPassPlan,
    mut uploaded: std::collections::BTreeSet<u64>,
) -> (GlSceneFrame, GlSceneFrame) {
    for (frame, batches) in [
        (&mut frames.0, &plan.opaque),
        (&mut frames.1, &plan.transparent),
    ] {
        let ids: std::collections::BTreeSet<_> = batches.iter().map(|batch| batch.mesh).collect();
        let count = ids.iter().filter(|id| uploaded.remove(id)).count();
        frame.meshes.uploaded += count;
        frame.meshes.reused = frame.meshes.reused.saturating_sub(count);
    }
    frames
}

/// Owns mesh and instance buffers while callers provide batching, textures,
/// camera, lighting, and the destination framebuffer.
pub struct GlSceneRenderer {
    meshes: SceneMeshCache<GlMeshDevice>,
    instances: InstancePresentation<GlInstanceDevice>,
    draw: GlInstancedDraw,
    transparent: Option<(InstancePresentation<GlInstanceDevice>, GlInstancedDraw)>,
    instance_api: GlInstanceApi,
    draw_api: GlDrawApi,
    instance_budget: usize,
    batcher: RenderBatcher,
    mesh_retention: GlSceneMeshRetention,
    occlusion_enabled: bool,
    occlusion_stats: crate::SceneOcclusionStats,
}

impl GlSceneRenderer {
    /// Present a world with one ordering policy for regular, HLOD and virtual
    /// textured geometry. Visibility is applied before sorting and streaming.
    #[allow(clippy::too_many_arguments)]
    pub fn render_world_presented(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlVirtualWorldView<'_>,
        mut virtual_textures: Option<&mut crate::GlSceneVirtualTextures>,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        forward: [f32; 3],
        mut visible: impl FnMut(u64) -> bool,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(crate::WorldTerrainStats, crate::GlVirtualTextureFrame), String> {
        validate_world_camera(view.terrain, view.material)?;
        if !forward.iter().all(|v| v.is_finite()) || forward.iter().all(|v| *v == 0.) {
            return Err("Invalid render ordering camera".into());
        }
        if let Some(virtual_textures) = virtual_textures.as_ref() {
            if !virtual_textures.registry().matches_scene(scene) {
                return Err("Rebuild virtual textures after changing scene bindings".into());
            }
        }
        let mut prepared = if let Some(selection) = view.selection {
            let proxies: Vec<_> = selection.proxies.iter().map(|p| p.mesh).collect();
            let mut prepared = terrain.prepare_world_render_with_assets(
                &mut self.batcher,
                scene,
                view.terrain,
                &proxies,
            )?;
            let frustum = ViewFrustum::from_view_projection(view.terrain.view_projection)?;
            crate::apply_hlod_selection(
                &prepared.scene,
                &mut prepared.batches,
                selection,
                &frustum,
            )?;
            prepared
        } else {
            terrain.prepare_world_render(&mut self.batcher, scene, view.terrain)?
        };
        let terrain_meshes: std::collections::HashSet<_> =
            scene.terrains.iter().map(|terrain| terrain.mesh).collect();
        let terrain_objects: std::collections::HashSet<_> = scene
            .objects
            .iter()
            .filter(|object| object.mesh.is_some_and(|id| terrain_meshes.contains(&id)))
            .map(|object| object.id)
            .collect();
        for batch in &mut prepared.batches {
            batch.instances.retain(|instance| visible(instance.object));
        }
        prepared.batches.retain(|batch| !batch.instances.is_empty());
        self.occlusion_stats = if self.occlusion_enabled && !program.is_depth() {
            crate::scene_occlusion::filter(
                &prepared.scene,
                &mut prepared.batches,
                view.material.view_projection,
            )
        } else {
            Default::default()
        };
        let visible_terrain_instances = prepared
            .batches
            .iter()
            .flat_map(|b| &b.instances)
            .filter(|instance| terrain_objects.contains(&instance.object))
            .count();
        let stats = crate::WorldTerrainStats {
            loaded_chunks: prepared.loaded_chunks,
            rebuilt_chunks: prepared.rebuilt_chunks,
            removed_chunks: prepared.removed_chunks,
            visible_terrain_instances,
        };
        let streaming = match (virtual_textures.as_deref_mut(), view.viewport) {
            (Some(virtual_textures), Some(viewport)) => virtual_textures.prepare_frame(
                scene,
                &prepared.scene,
                &prepared.batches,
                view.material.view_projection,
                viewport,
            )?,
            _ => Default::default(),
        };
        let passes = crate::plan_render_passes(
            &prepared.scene,
            prepared.batches,
            view.terrain.camera,
            forward,
        )?;
        let water_visible = passes
            .transparent
            .iter()
            .any(|batch| batch.mesh == gana_core::water_mesh_id());
        program.clear_water_scene();
        let mut state = state;
        let state = |pass| {
            if pass == GlScenePass::Transparent && water_visible && !program.is_depth() {
                program.capture_water_scene(view.material)?;
            }
            state(pass)
        };
        let result = if let Some(virtual_textures) = virtual_textures {
            let mut bind = |id, channel| virtual_textures.bind(id, channel);
            self.render_ordered_virtual_prevalidated(
                &prepared.scene,
                &passes,
                &mut GlVirtualSurfaceBindings {
                    textures,
                    scene_textures: virtual_textures.registry(),
                    bind_atlas: &mut bind,
                },
                program,
                view.material,
                state,
            )
        } else {
            self.render_ordered(
                &prepared.scene,
                &passes,
                textures,
                program,
                view.material,
                state,
            )
        };
        program.clear_water_scene();
        result?;
        Ok((stats, streaming))
    }

    /// Draw a prepared plan with caller-owned blend and depth state. The state
    /// callback must restore its saved state when passed `Restore`.
    pub fn render_ordered(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(GlSceneFrame, GlSceneFrame), String> {
        let uploaded = self.prepare_ordered_meshes(scene, plan)?;
        let pins = prepare_scene_textures(scene, plan.batches(), textures, program.is_depth())?;
        let result = render_passes(state, |transparent| {
            let batches = if transparent {
                &plan.transparent
            } else {
                &plan.opaque
            };
            self.render_selected(scene, batches, textures, program, frame, Some(transparent))
        })
        .map(|frames| record_ordered_uploads(frames, plan, uploaded));
        textures.release_texture_pins(pins);
        result
    }

    /// # Safety
    /// Both APIs must belong to the same context, kept current on this thread
    /// during all operations and destruction.
    pub unsafe fn new(
        buffers: GlInstanceApi,
        draws: GlDrawApi,
        mesh_budget: usize,
        instance_budget: usize,
    ) -> Result<Self, String> {
        let draw = unsafe { GlInstancedDraw::new(draws)? };
        Ok(Self {
            meshes: SceneMeshCache::new(unsafe { GlMeshDevice::new(buffers, mesh_budget) }),
            instances: InstancePresentation::new(unsafe {
                GlInstanceDevice::new(buffers, instance_budget)
            }),
            draw,
            transparent: None,
            instance_api: buffers,
            draw_api: draws,
            instance_budget,
            batcher: RenderBatcher::default(),
            mesh_retention: GlSceneMeshRetention::default(),
            occlusion_enabled: true,
            occlusion_stats: Default::default(),
        })
    }

    pub fn set_mesh_retention(&mut self, retention: GlSceneMeshRetention) {
        self.mesh_retention = retention;
    }

    /// Enable conservative CPU occlusion for presented color frames.
    pub fn set_occlusion_enabled(&mut self, enabled: bool) {
        self.occlusion_enabled = enabled;
    }

    /// Visibility counters from the last presented frame.
    pub fn occlusion_stats(&self) -> crate::SceneOcclusionStats {
        self.occlusion_stats
    }

    /// Change the GPU mesh payload budget. Retain the desired meshes first if
    /// the new budget is below current residency.
    pub fn set_mesh_budget(&mut self, budget: usize) -> Result<(), String> {
        self.meshes.set_budget(budget)
    }

    /// Release cached mesh buffers outside the supplied complete live set.
    pub fn retain_meshes(&mut self, ids: impl IntoIterator<Item = u64>) -> usize {
        self.meshes.retain(ids)
    }

    /// Upload the union of both passes before changing render state. On an
    /// upload failure, completed uploads remain cached for a retry.
    fn prepare_ordered_meshes(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
    ) -> Result<std::collections::BTreeSet<u64>, String> {
        let bytes = plan
            .batches()
            .try_fold(0usize, |total, batch| {
                batch
                    .instances
                    .len()
                    .checked_mul(crate::INSTANCE_FLOATS * std::mem::size_of::<f32>())
                    .and_then(|bytes| total.checked_add(bytes))
            })
            .ok_or("Ordered instance payload overflow")?;
        if bytes > self.instance_budget {
            return Err("Ordered instance payload exceeds the shared budget".into());
        }
        let ids: std::collections::BTreeSet<_> = plan.batches().map(|batch| batch.mesh).collect();
        let uploaded = ids
            .iter()
            .copied()
            .filter(|&id| !self.meshes.contains(id))
            .collect();
        let keep: Vec<_> = if self.mesh_retention == GlSceneMeshRetention::VisibleBatches {
            Vec::new()
        } else {
            scene.assets.iter().map(|asset| asset.id).collect()
        };
        self.meshes.sync_retained(scene, ids, keep)?;
        Ok(uploaded)
    }

    /// Select LODs, cull static scene meshes against the caller's OpenGL view
    /// frustum, then upload and draw the remaining batches. The caller owns
    /// camera-frame consistency, target binding and target clearing. Terrain
    /// and built-in editor geometry remain on their dedicated paths.
    pub fn render_culled(
        &mut self,
        scene: &Scene,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        view: GlSceneView,
    ) -> Result<GlCulledSceneFrame, String> {
        let frustum = ViewFrustum::from_view_projection(view.material_frame.view_projection)?;
        let (batches, culling) = self.batcher.build_in_frustum_with_stats(
            scene,
            view.material_frame.eye,
            &frustum,
            view.max_instances,
        )?;
        let scene = self.render(scene, &batches, textures, program, &view.material_frame)?;
        Ok(GlCulledSceneFrame { culling, scene })
    }

    /// Render the world while excluding objects hidden by the caller.
    /// Filtering instances preserves parent transforms and collision state.
    pub fn render_world_filtered(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlWorldView<'_>,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        mut visible: impl FnMut(u64) -> bool,
    ) -> Result<(GlSceneFrame, crate::WorldTerrainStats), String> {
        validate_world_camera(view.terrain, view.material)?;
        let mut prepared = terrain.prepare_world_render(&mut self.batcher, scene, view.terrain)?;
        let terrain_objects: std::collections::HashSet<_> = scene
            .objects
            .iter()
            .filter(|object| object.mesh.is_some_and(|id| scene.terrain(id).is_some()))
            .map(|object| object.id)
            .collect();
        let mut visible_terrain_instances = 0;
        for batch in &mut prepared.batches {
            batch.instances.retain(|instance| {
                let keep = visible(instance.object);
                if keep && terrain_objects.contains(&instance.object) {
                    visible_terrain_instances += 1;
                }
                keep
            });
        }
        prepared.batches.retain(|batch| !batch.instances.is_empty());
        let stats = crate::WorldTerrainStats {
            loaded_chunks: prepared.loaded_chunks,
            rebuilt_chunks: prepared.rebuilt_chunks,
            removed_chunks: prepared.removed_chunks,
            visible_terrain_instances,
        };
        let rendered = self.render(
            &prepared.scene,
            &prepared.batches,
            textures,
            program,
            view.material,
        )?;
        Ok((rendered, stats))
    }

    /// Render static geometry and streamed terrain through the same material
    /// program and GPU caches. The caller owns the framebuffer and clearing.
    pub fn render_world(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: crate::WorldTerrainView,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
    ) -> Result<(GlSceneFrame, crate::WorldTerrainStats), String> {
        validate_world_camera(view, frame)?;
        let prepared = terrain.prepare_world_render(&mut self.batcher, scene, view)?;
        let stats = crate::WorldTerrainStats {
            loaded_chunks: prepared.loaded_chunks,
            rebuilt_chunks: prepared.rebuilt_chunks,
            removed_chunks: prepared.removed_chunks,
            visible_terrain_instances: prepared.visible_terrain_instances,
        };
        let rendered = self.render(&prepared.scene, &prepared.batches, textures, program, frame)?;
        Ok((rendered, stats))
    }

    /// Prepare terrain and visible meshes, stream their virtual pages, then draw.
    pub fn render_world_virtual(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlVirtualWorldView<'_>,
        surfaces: &mut GlWorldVirtualBindings<'_>,
        program: &crate::GlMaterialProgram,
        mut visible: impl FnMut(u64) -> bool,
    ) -> Result<
        (
            GlSceneFrame,
            crate::WorldTerrainStats,
            crate::GlVirtualTextureFrame,
        ),
        String,
    > {
        validate_world_camera(view.terrain, view.material)?;
        if !surfaces.virtual_textures.registry().matches_scene(scene) {
            return Err("Rebuild virtual textures after changing scene bindings".into());
        }
        let mut prepared = if let Some(selection) = view.selection {
            let proxies: Vec<_> = selection.proxies.iter().map(|p| p.mesh).collect();
            let mut prepared = terrain.prepare_world_render_with_assets(
                &mut self.batcher,
                scene,
                view.terrain,
                &proxies,
            )?;
            let frustum = ViewFrustum::from_view_projection(view.terrain.view_projection)?;
            crate::apply_hlod_selection(
                &prepared.scene,
                &mut prepared.batches,
                selection,
                &frustum,
            )?;
            prepared
        } else {
            terrain.prepare_world_render(&mut self.batcher, scene, view.terrain)?
        };
        let terrain_objects: std::collections::HashSet<_> = scene
            .objects
            .iter()
            .filter(|object| object.mesh.is_some_and(|id| scene.terrain(id).is_some()))
            .map(|object| object.id)
            .collect();
        let mut visible_terrain_instances = 0;
        for batch in &mut prepared.batches {
            batch.instances.retain(|instance| {
                let keep = visible(instance.object);
                if keep && terrain_objects.contains(&instance.object) {
                    visible_terrain_instances += 1;
                }
                keep
            });
        }
        prepared.batches.retain(|batch| !batch.instances.is_empty());
        let stats = crate::WorldTerrainStats {
            loaded_chunks: prepared.loaded_chunks,
            rebuilt_chunks: prepared.rebuilt_chunks,
            removed_chunks: prepared.removed_chunks,
            visible_terrain_instances,
        };
        let streaming = if let Some(viewport) = view.viewport {
            surfaces.virtual_textures.prepare_frame(
                scene,
                &prepared.scene,
                &prepared.batches,
                view.material.view_projection,
                viewport,
            )?
        } else {
            Default::default()
        };
        let virtual_textures = &*surfaces.virtual_textures;
        let mut bind = |id, channel| virtual_textures.bind(id, channel);
        let mut bindings = GlVirtualSurfaceBindings {
            textures: surfaces.textures,
            scene_textures: virtual_textures.registry(),
            bind_atlas: &mut bind,
        };
        let rendered = self.render_virtual_selected(
            &prepared.scene,
            &prepared.batches,
            &mut bindings,
            program,
            view.material,
            None,
        )?;
        Ok((rendered, stats, streaming))
    }

    /// Render terrain and static meshes using a previously selected HLOD view.
    pub fn render_world_hlod(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlHlodWorldView<'_>,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
    ) -> Result<(GlSceneFrame, crate::WorldTerrainStats), String> {
        validate_world_camera(view.terrain, view.material)?;
        let proxies: Vec<_> = view.selection.proxies.iter().map(|p| p.mesh).collect();
        let mut prepared = terrain.prepare_world_render_with_assets(
            &mut self.batcher,
            scene,
            view.terrain,
            &proxies,
        )?;
        let frustum = ViewFrustum::from_view_projection(view.terrain.view_projection)?;
        crate::apply_hlod_selection(
            &prepared.scene,
            &mut prepared.batches,
            view.selection,
            &frustum,
        )?;
        let stats = crate::WorldTerrainStats {
            loaded_chunks: prepared.loaded_chunks,
            rebuilt_chunks: prepared.rebuilt_chunks,
            removed_chunks: prepared.removed_chunks,
            visible_terrain_instances: prepared.visible_terrain_instances,
        };
        let rendered = self.render(
            &prepared.scene,
            &prepared.batches,
            textures,
            program,
            view.material,
        )?;
        Ok((rendered, stats))
    }

    /// Render integrated terrain and static meshes in opaque and transparent
    /// passes. The state callback must restore the caller's state on `Restore`.
    pub fn render_world_ordered(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlOrderedWorldView<'_>,
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<((GlSceneFrame, GlSceneFrame), crate::WorldTerrainStats), String> {
        let frame = view.material;
        let terrain_view = view.terrain;
        validate_world_camera(terrain_view, frame)?;
        let prepared = terrain.prepare_world_ordered_render(
            &mut self.batcher,
            scene,
            terrain_view,
            view.forward,
        )?;
        let rendered = self.render_ordered(
            &prepared.scene,
            &prepared.passes,
            textures,
            program,
            frame,
            state,
        )?;
        Ok((rendered, prepared.terrain))
    }

    /// Prepare terrain, request projected mips and render both passes. The
    /// caller must provide enough upload budget to install a fallback mip for
    /// each newly visible texture before it can be drawn.
    pub fn render_world_ordered_projected(
        &mut self,
        scene: &Scene,
        terrain: &mut crate::SceneTerrain,
        view: GlOrderedWorldView<'_>,
        streaming: GlWorldMipStreaming<'_>,
        program: &crate::GlMaterialProgram,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<
        (
            (GlSceneFrame, GlSceneFrame),
            crate::WorldTerrainStats,
            crate::GlMipUploadStats,
        ),
        String,
    > {
        let frame = view.material;
        let terrain_view = view.terrain;
        validate_world_camera(terrain_view, frame)?;
        let limits = streaming.limits;
        if limits.viewport.contains(&0) {
            return Err("World texture projection requires a nonzero viewport".into());
        }
        let prepared = terrain.prepare_world_ordered_render(
            &mut self.batcher,
            scene,
            terrain_view,
            view.forward,
        )?;
        let mut uploads = crate::GlMipUploadStats::default();
        if streaming.retention == GlWorldMipRetention::VisibleExclusive {
            // Drain prior uploads before releasing old roots or registering new
            // ones. This lets a new world fit within the same pinned budget.
            uploads = streaming
                .textures
                .flush_pending_budgeted(limits.max_uploads, limits.max_upload_bytes)?;
            if uploads.queued != 0 {
                return Err("World mip uploads are not ready, retry with upload budget: previous uploads remain queued".into());
            }
            uploads.released_textures = streaming
                .textures
                .retain_ordered(&prepared.scene, &prepared.passes)?;
        }
        streaming.projection.update_ordered_detailed(
            &prepared.scene,
            &prepared.passes,
            frame.view_projection,
            limits.viewport,
            limits.max_triangles,
        )?;
        if let Some(sources) = streaming.sources {
            streaming.textures.prepare_ordered_projected_with_sources(
                &prepared.scene,
                &prepared.passes,
                streaming.projection,
                sources,
            )?;
        } else {
            streaming.textures.prepare_ordered_projected(
                &prepared.scene,
                &prepared.passes,
                streaming.projection,
            )?;
        }
        let current = streaming.textures.update_budgeted(
            limits.max_uploads.saturating_sub(uploads.uploads),
            limits.max_upload_bytes.saturating_sub(uploads.bytes),
        )?;
        uploads.uploads += current.uploads;
        uploads.bytes = uploads.bytes.saturating_add(current.bytes);
        uploads.queued = current.queued;
        streaming
            .textures
            .validate_ordered_projected(&prepared.scene, &prepared.passes, streaming.projection)
            .map_err(|error| {
                format!("World mip uploads are not ready, retry with upload budget: {error}")
            })?;
        let rendered = self.render_ordered_projected(
            &prepared.scene,
            &prepared.passes,
            GlProjectedSurfaceBindings {
                textures: streaming.textures,
                projection: streaming.projection,
            },
            program,
            frame,
            state,
        )?;
        Ok((rendered, prepared.terrain, uploads))
    }

    /// Upload visible mesh assets, submit their instances and bind each source
    /// material and texture before drawing. The caller owns and binds the HDR
    /// or display target and clears it before invoking this method.
    pub fn render(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &crate::MaterialFrame,
    ) -> Result<GlSceneFrame, String> {
        self.render_selected(scene, batches, textures, program, frame, None)
    }

    /// Draw scene material channels using registered virtual textures.
    /// Nonvirtual channels continue to use the ordinary texture device.
    pub fn render_virtual(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        surfaces: &mut GlVirtualSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
    ) -> Result<GlSceneFrame, String> {
        if !surfaces.scene_textures.matches_scene(scene) {
            return Err(
                "Rebuild virtual texture registrations after changing scene bindings".into(),
            );
        }
        self.render_virtual_selected(scene, batches, surfaces, program, frame, None)
    }

    /// Draw opaque and transparent passes with the same virtual registrations.
    pub fn render_ordered_virtual(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        surfaces: &mut GlVirtualSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(GlSceneFrame, GlSceneFrame), String> {
        if !surfaces.scene_textures.matches_scene(scene) {
            return Err(
                "Rebuild virtual texture registrations after changing scene bindings".into(),
            );
        }
        self.render_ordered_virtual_prevalidated(scene, plan, surfaces, program, frame, state)
    }

    // The world path validates the source scene before constructing its compact
    // geometry snapshot. That snapshot intentionally omits the binding catalog.
    fn render_ordered_virtual_prevalidated(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        surfaces: &mut GlVirtualSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(GlSceneFrame, GlSceneFrame), String> {
        let uploaded = self.prepare_ordered_meshes(scene, plan)?;
        let pins = prepare_scene_textures_with(
            scene,
            plan.batches(),
            surfaces.textures,
            program.is_depth(),
            |mesh, slot, surface| {
                virtual_fallback_surface(
                    surfaces.scene_textures,
                    mesh,
                    Some(slot),
                    surface,
                    program.is_depth(),
                )
            },
        )?;
        let result = render_passes(state, |transparent| {
            let batches = if transparent {
                &plan.transparent
            } else {
                &plan.opaque
            };
            self.render_virtual_selected(
                scene,
                batches,
                surfaces,
                program,
                frame,
                Some(transparent),
            )
        })
        .map(|frames| record_ordered_uploads(frames, plan, uploaded));
        surfaces.textures.release_texture_pins(pins);
        result
    }

    fn render_virtual_selected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        surfaces: &mut GlVirtualSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        transparent: Option<bool>,
    ) -> Result<GlSceneFrame, String> {
        use crate::VirtualMaterialMap as Map;
        let pins = if transparent.is_none() {
            Some(prepare_scene_textures_with(
                scene,
                batches.iter(),
                surfaces.textures,
                program.is_depth(),
                |mesh, slot, surface| {
                    virtual_fallback_surface(
                        surfaces.scene_textures,
                        mesh,
                        Some(slot),
                        surface,
                        program.is_depth(),
                    )
                },
            )?)
        } else {
            None
        };
        let result = self.render_with(
            scene,
            SceneDrawSelection {
                batches,
                transparent,
            },
            program,
            frame,
            |id, slot, mesh, surface| {
                let surface = virtual_fallback_surface(
                    surfaces.scene_textures,
                    id,
                    slot,
                    surface,
                    program.is_depth(),
                );
                surfaces.textures.bind_surface(mesh, surface)
            },
            |mesh, slot| {
                let Some(slot) = slot else { return Ok(()) };
                for channel in [
                    Map::BaseColor,
                    Map::Normal,
                    Map::MetallicRoughness,
                    Map::Emissive,
                    Map::Occlusion,
                ] {
                    if program.is_depth() && channel != Map::BaseColor {
                        continue;
                    }
                    if let Some(texture) = surfaces.scene_textures.texture(mesh, slot, channel) {
                        let info = surfaces
                            .scene_textures
                            .info(texture)
                            .ok_or("Missing virtual texture metadata")?;
                        let columns = (surfaces.bind_atlas)(texture, channel)?;
                        program.bind_virtual_map(channel, info, columns)?;
                    }
                }
                Ok(())
            },
        );
        let cleanup = surfaces.textures.unbind_surface();
        if let Some(pins) = pins {
            surfaces.textures.release_texture_pins(pins);
        }
        finish_surface_render(result, cleanup)
    }

    fn render_selected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        textures: &mut GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        transparent: Option<bool>,
    ) -> Result<GlSceneFrame, String> {
        let pins = if transparent.is_none() {
            Some(prepare_scene_textures(
                scene,
                batches.iter(),
                textures,
                program.is_depth(),
            )?)
        } else {
            None
        };
        let result = self.render_with(
            scene,
            SceneDrawSelection {
                batches,
                transparent,
            },
            program,
            frame,
            |_, _, mesh, surface| {
                textures.bind_surface(
                    mesh,
                    if program.is_depth() {
                        surface.depth_textures()
                    } else {
                        surface
                    },
                )
            },
            |_, _| Ok(()),
        );
        let cleanup = textures.unbind_surface();
        if let Some(pins) = pins {
            textures.release_texture_pins(pins);
        }
        finish_surface_render(result, cleanup)
    }

    /// Render with separately uploaded, budgeted material mips.
    pub fn render_streamed(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        textures: &mut GlStreamedSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
    ) -> Result<GlSceneFrame, String> {
        self.render_streamed_selected(scene, batches, textures, program, frame, None)
    }

    /// Draw ordered passes with separately uploaded material mips.
    pub fn render_ordered_streamed(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        textures: &mut GlStreamedSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(GlSceneFrame, GlSceneFrame), String> {
        let uploaded = self.prepare_ordered_meshes(scene, plan)?;
        render_passes(state, |transparent| {
            let batches = if transparent {
                &plan.transparent
            } else {
                &plan.opaque
            };
            self.render_streamed_selected(
                scene,
                batches,
                textures,
                program,
                frame,
                Some(transparent),
            )
        })
        .map(|frames| record_ordered_uploads(frames, plan, uploaded))
    }

    fn render_streamed_selected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        textures: &mut GlStreamedSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        transparent: Option<bool>,
    ) -> Result<GlSceneFrame, String> {
        let result = self.render_with(
            scene,
            SceneDrawSelection {
                batches,
                transparent,
            },
            program,
            frame,
            |_, _, mesh, surface| {
                let levels = SurfaceMipStream::projected_levels(
                    mesh,
                    surface,
                    (textures.projected_pixels)(mesh, surface),
                )?;
                textures
                    .device
                    .bind_surface(textures.stream, mesh, surface, levels)
            },
            |_, _| Ok(()),
        );
        let cleanup = textures.device.unbind_surface();
        finish_surface_render(result, cleanup)
    }

    /// Render using the same per-mesh projection used to request streamed mips.
    pub fn render_projected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        textures: &crate::GlSurfaceMipStream,
        projection: &TextureProjection,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
    ) -> Result<GlSceneFrame, String> {
        self.render_projected_selected(
            scene,
            batches,
            &GlProjectedSurfaceBindings {
                textures,
                projection,
            },
            program,
            frame,
            None,
        )
    }

    /// Draw ordered passes using the same projected mip requests as the stream.
    pub fn render_ordered_projected(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        surfaces: GlProjectedSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        state: impl FnMut(GlScenePass) -> Result<(), String>,
    ) -> Result<(GlSceneFrame, GlSceneFrame), String> {
        let uploaded = self.prepare_ordered_meshes(scene, plan)?;
        render_passes(state, |transparent| {
            let batches = if transparent {
                &plan.transparent
            } else {
                &plan.opaque
            };
            self.render_projected_selected(
                scene,
                batches,
                &surfaces,
                program,
                frame,
                Some(transparent),
            )
        })
        .map(|frames| record_ordered_uploads(frames, plan, uploaded))
    }

    fn render_projected_selected(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        surfaces: &GlProjectedSurfaceBindings<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        transparent: Option<bool>,
    ) -> Result<GlSceneFrame, String> {
        let (device, stream) = surfaces.textures.bindings();
        let result = self.render_with(
            scene,
            SceneDrawSelection {
                batches,
                transparent,
            },
            program,
            frame,
            |id, _, mesh, surface| {
                let pixels = surfaces
                    .projection
                    .pixels(id)
                    .ok_or("Missing texture projection")?;
                let levels = SurfaceMipStream::projected_levels(mesh, surface, pixels)?;
                device.bind_surface(stream, mesh, surface, levels)
            },
            |_, _| Ok(()),
        );
        let cleanup = device.unbind_surface();
        finish_surface_render(result, cleanup)
    }

    fn render_with(
        &mut self,
        scene: &Scene,
        selection: SceneDrawSelection<'_>,
        program: &crate::GlMaterialProgram,
        frame: &MaterialFrame,
        mut bind: impl FnMut(
            u64,
            Option<u32>,
            &Mesh,
            RenderSurface,
        ) -> Result<SurfaceTextureSet, String>,
        mut after_bind: impl FnMut(u64, Option<u32>) -> Result<(), String>,
    ) -> Result<GlSceneFrame, String> {
        let SceneDrawSelection {
            batches,
            transparent,
        } = selection;
        let result = (|| {
            let keep: Vec<_> = if self.mesh_retention == GlSceneMeshRetention::VisibleBatches
                && transparent.is_none()
            {
                Vec::new()
            } else {
                scene.assets.iter().map(|asset| asset.id).collect()
            };
            let mesh_stats =
                self.meshes
                    .sync_retained(scene, batches.iter().map(|batch| batch.mesh), keep)?;
            // Keep the two passes resident independently. Submitting each pass
            // through one tracker would evict the other pass every frame.
            if transparent == Some(true) && batches.is_empty() {
                if let Some((instances, _)) = &mut self.transparent {
                    instances.release()?;
                }
                return Ok(GlSceneFrame {
                    meshes: mesh_stats,
                    draws: Default::default(),
                    memory: self.memory(),
                });
            }
            if transparent == Some(true) && self.transparent.is_none() {
                self.transparent = Some((
                    InstancePresentation::new(unsafe {
                        GlInstanceDevice::new(self.instance_api, self.instance_budget)
                    }),
                    unsafe { GlInstancedDraw::new(self.draw_api)? },
                ));
            }
            let (instances, draw) = if transparent == Some(true) {
                let (instances, draw) = self
                    .transparent
                    .as_mut()
                    .expect("initialized transparent pass");
                (instances, draw)
            } else {
                (&mut self.instances, &mut self.draw)
            };
            instances.submit(batches)?;
            program.bind_frame(frame)?;
            let sources = &self.meshes;
            let draws = draw.draw_batches_filtered(
                self.meshes.device(),
                instances.device(),
                batches,
                |key, range, material| {
                    if transparent.is_none() && !program.is_depth() {
                        return true;
                    }
                    sources.source(key.mesh).is_some_and(|mesh| {
                        crate::render_order::draw_range_selected(
                            key.mesh,
                            mesh,
                            range.material,
                            material,
                            transparent,
                            program.is_depth(),
                        )
                    })
                },
                |key, range, override_material| {
                    let mesh = sources
                        .source(key.mesh)
                        .ok_or("Missing scene mesh source")?;
                    let surface =
                        crate::resolve_render_surface(mesh, range.material, override_material);
                    let maps = bind(key.mesh, range.material, mesh, surface)?;
                    program.bind_surface(surface, maps)?;
                    if key.mesh == gana_core::water_mesh_id() {
                        program.bind_water(&scene.water_waves, scene.lighting.cloud_coverage)?;
                    }
                    after_bind(key.mesh, range.material)
                },
            )?;
            Ok(GlSceneFrame {
                meshes: mesh_stats,
                draws,
                memory: self.memory(),
            })
        })();
        program.unbind();
        result
    }

    pub fn memory(&self) -> GlSceneMemory {
        GlSceneMemory {
            mesh_bytes: self.meshes.device().bytes(),
            instance_bytes: self.instances.device().bytes().saturating_add(
                self.transparent
                    .as_ref()
                    .map_or(0, |(instances, _)| instances.device().bytes()),
            ),
            resident_meshes: self.meshes.len(),
        }
    }

    /// Release buffers while the OpenGL context is still current.
    pub fn release(&mut self) -> Result<(), String> {
        self.instances.release()?;
        if let Some((instances, _)) = &mut self.transparent {
            instances.release()?;
        }
        self.transparent = None;
        self.meshes.clear();
        self.batcher.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_fallback_keeps_only_channels_needed_by_the_pass() {
        use gana_core::{
            Material, MeshAsset, NormalTexture, Texture, TextureUsage, VirtualTextureBinding,
            VirtualTextureSource,
        };
        use std::sync::Arc;
        struct Source;
        impl VirtualTextureSource for Source {
            fn dimensions(&self) -> (u32, u32, u32) {
                (64, 32, 32)
            }
            fn usage(&self) -> TextureUsage {
                TextureUsage::Color
            }
            fn read_page(&self, _: u8, _: u32, _: u32) -> Result<Texture, String> {
                Texture::new(32, 32, vec![255; 32 * 32 * 4])
            }
        }
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_normal_textures(vec![Some(NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let asset = MeshAsset::new("Triangle".into(), mesh).unwrap();
        let id = asset.id;
        let mut scene = Scene::default();
        scene.assets.push(asset);
        scene
            .set_virtual_texture_binding(VirtualTextureBinding {
                mesh: id,
                material: 0,
                channel: gana_core::MaterialTextureChannel::BaseColor,
                manifest: "textures/base.gvt".into(),
            })
            .unwrap();
        let virtuals =
            crate::SceneVirtualTextures::new(&scene, 4, 2, |_| Ok(Arc::new(Source))).unwrap();
        let surface = crate::resolve_render_surface(&scene.assets[0].mesh, Some(0), None);
        let lit = virtual_fallback_surface(&virtuals, id, Some(0), surface, false);
        assert!(lit.base.is_none());
        assert!(lit.normal.is_some());
        let depth = virtual_fallback_surface(&virtuals, id, Some(0), surface, true);
        assert!(depth.base.is_none());
        assert!(depth.normal.is_none());
        let fallback = virtual_fallback_surface(&virtuals, id, None, surface, true);
        assert_eq!(fallback.base, surface.base);
        assert!(fallback.normal.is_none());
    }

    #[test]
    fn world_camera_validation_rejects_invalid_and_mismatched_frames() {
        let camera = crate::RenderCamera::perspective(
            [0.; 3],
            [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            1.,
            [800, 600],
            [0.1, 100.],
        )
        .unwrap();
        let view = camera.terrain_view(10., 2., 1, 100).unwrap();
        let frame = camera.material_frame(Default::default()).unwrap();
        assert!(validate_world_camera(view, &frame).is_ok());
        let mut invalid = frame;
        invalid.ambient_color[0] = f32::NAN;
        assert!(validate_world_camera(view, &invalid).is_err());
        let mut mismatched = frame;
        mismatched.eye[0] = 1.;
        assert!(validate_world_camera(view, &mismatched).is_err());
    }

    #[test]
    fn surface_cleanup_preserves_both_errors() {
        assert_eq!(finish_surface_render(Ok(7), Ok(())), Ok(7));
        assert_eq!(
            finish_surface_render::<()>(Err("draw".into()), Ok(())),
            Err("draw".into())
        );
        assert_eq!(
            finish_surface_render(Ok(7), Err("unbind".into())),
            Err("unbind".into())
        );
        assert_eq!(
            finish_surface_render::<()>(Err("draw".into()), Err("unbind".into())),
            Err("draw\nSurface cleanup failed: unbind".into())
        );
    }

    #[test]
    fn ordered_passes_restore_after_state_or_draw_errors() {
        for failure in 0..5 {
            let mut events = Vec::new();
            let result = render_passes(
                |pass| {
                    events.push(pass);
                    if (failure == 0 && pass == GlScenePass::Opaque)
                        || (failure == 1 && pass == GlScenePass::Transparent)
                        || (failure == 4 && pass == GlScenePass::Restore)
                    {
                        return Err("state failure".into());
                    }
                    Ok(())
                },
                |transparent| {
                    if (failure == 2 && !transparent) || (failure == 3 && transparent) {
                        Err("draw failure".into())
                    } else {
                        Ok(GlSceneFrame::default())
                    }
                },
            );
            assert!(result.is_err());
            assert_eq!(events.last(), Some(&GlScenePass::Restore));
        }
    }

    #[test]
    fn ordered_passes_report_both_draw_and_restore_failures() {
        let error = render_passes(
            |pass| {
                if pass == GlScenePass::Restore {
                    Err("restore".into())
                } else {
                    Ok(())
                }
            },
            |_| Err("draw".into()),
        )
        .unwrap_err();
        assert!(error.contains("draw") && error.contains("restore"));
    }
}
