//! OpenGL presentation for visible static scene mesh batches.
use crate::{
    FrustumCullStats, GlDrawApi, GlDrawStats, GlInstanceApi, GlInstanceDevice, GlInstancedDraw,
    GlMeshDevice, GlTextureDevice, InstancePresentation, MaterialFrame, MeshSyncStats, RenderBatch,
    RenderBatcher, SceneMeshCache, ViewFrustum,
};
use gana_core::Scene;

/// GPU payload sizes owned by the static scene renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlSceneMemory {
    pub mesh_bytes: usize,
    pub instance_bytes: usize,
    pub resident_meshes: usize,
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

/// Shared camera frame used to cull and draw one runtime scene view.
#[derive(Clone, Copy, Debug)]
pub struct GlSceneView {
    pub max_instances: usize,
    pub material_frame: MaterialFrame,
}

/// Owns mesh and instance buffers while callers provide batching, textures,
/// camera, lighting, and the destination framebuffer.
pub struct GlSceneRenderer {
    meshes: SceneMeshCache<GlMeshDevice>,
    instances: InstancePresentation<GlInstanceDevice>,
    draw: GlInstancedDraw,
    batcher: RenderBatcher,
}

impl GlSceneRenderer {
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
            batcher: RenderBatcher::default(),
        })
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
        let result = (|| {
            self.meshes
                .retain(scene.assets.iter().map(|asset| asset.id));
            let mesh_stats = self
                .meshes
                .sync(scene, batches.iter().map(|batch| batch.mesh))?;
            self.instances.submit(batches)?;
            program.bind_frame(frame)?;
            let sources = &self.meshes;
            let draws = self.draw.draw_batches(
                self.meshes.device(),
                self.instances.device(),
                batches,
                |key, range, override_material| {
                    let mesh = sources
                        .source(key.mesh)
                        .ok_or("Missing scene mesh source")?;
                    let surface =
                        crate::resolve_render_surface(mesh, range.material, override_material);
                    let maps = textures.bind_surface(mesh, surface)?;
                    program.bind_surface(surface, maps)
                },
            )?;
            Ok(GlSceneFrame {
                meshes: mesh_stats,
                draws,
                memory: self.memory(),
            })
        })();
        program.unbind();
        let cleanup = textures.unbind_surface();
        match (result, cleanup) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(frame), Ok(())) => Ok(frame),
        }
    }

    pub fn memory(&self) -> GlSceneMemory {
        GlSceneMemory {
            mesh_bytes: self.meshes.device().bytes(),
            instance_bytes: self.instances.device().bytes(),
            resident_meshes: self.meshes.len(),
        }
    }

    /// Release buffers while the OpenGL context is still current.
    pub fn release(&mut self) -> Result<(), String> {
        self.instances.release()?;
        self.meshes.clear();
        self.batcher.clear();
        Ok(())
    }
}
