//! OpenGL presentation of saved scene vegetation.
use crate::{
    GlDrawApi, GlDrawStats, GlInstanceApi, GlInstanceDevice, GlInstancedDraw, GlMeshDevice,
    InstancePresentation, MeshSyncStats, PlaySession, SceneMeshCache, VegetationUpdate,
};
use gana_core::{Mesh, Scene};

/// GPU payload sizes, excluding driver and allocator overhead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlVegetationMemory {
    pub mesh_bytes: usize,
    pub instance_bytes: usize,
    pub resident_meshes: usize,
}

#[derive(Debug)]
pub struct GlVegetationFrame {
    pub streaming: VegetationUpdate,
    pub culling: Option<crate::VegetationCullStats>,
    pub meshes: MeshSyncStats,
    pub draws: GlDrawStats,
    pub memory: GlVegetationMemory,
}

/// Owns the GPU resources and upload history for vegetation presentation.
/// The caller supplies the material shader and texture binding policy.
pub struct GlVegetationRenderer {
    meshes: SceneMeshCache<GlMeshDevice>,
    instances: InstancePresentation<GlInstanceDevice>,
    draw: GlInstancedDraw,
}

impl GlVegetationRenderer {
    /// # Safety
    /// Both APIs must refer to the same context, kept current on this thread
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
        })
    }

    /// Prepare, upload and draw the session's saved vegetation. Material
    /// callbacks receive the source mesh for resolving texture references.
    pub fn render(
        &mut self,
        session: &mut PlaySession,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        bind_material: impl FnMut(u64, &Mesh, crate::RenderSurface) -> Result<(), String>,
    ) -> Result<Option<GlVegetationFrame>, String> {
        let Some(frame) = session.prepare_vegetation_batches(observers, density)? else {
            self.release()?;
            return Ok(None);
        };
        self.draw_frame(session.scene(), frame, bind_material)
            .map(Some)
    }

    /// Render with managed texture units. The callback binds the shader and
    /// material factors and receives the resolved map presence for its uniforms.
    /// Both devices must use the same current context.
    pub fn render_textured(
        &mut self,
        session: &mut PlaySession,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        textures: &mut crate::GlTextureDevice,
        mut bind_material: impl FnMut(
            u64,
            crate::RenderSurface,
            crate::SurfaceTextureSet,
        ) -> Result<(), String>,
    ) -> Result<Option<GlVegetationFrame>, String> {
        let result = (|| {
            let Some(frame) = session.prepare_vegetation_batches(observers, density)? else {
                self.release()?;
                return Ok(None);
            };
            let pins = crate::gl_scene_renderer::prepare_scene_textures(
                session.scene(),
                frame.batches.iter(),
                textures,
                false,
            )?;
            let result = self
                .draw_frame(session.scene(), frame, |id, mesh, surface| {
                    let keys = textures.bind_surface(mesh, surface)?;
                    bind_material(id, surface, keys)
                })
                .map(Some);
            textures.release_texture_pins(pins);
            result
        })();
        let cleanup = textures.unbind_surface();
        match result {
            Err(error) => Err(error),
            Ok(frame) => {
                cleanup?;
                Ok(frame)
            }
        }
    }

    /// Render with the shared instanced material shader and managed textures.
    /// The frame supplies camera and lighting in world space. The program
    /// and material units are unbound when this call returns.
    pub fn render_lit(
        &mut self,
        session: &mut PlaySession,
        observers: &[[f64; 2]],
        density: impl FnMut(f64, f64) -> f64,
        textures: &mut crate::GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &crate::MaterialFrame,
    ) -> Result<Option<GlVegetationFrame>, String> {
        let frustum = crate::ViewFrustum::from_view_projection(frame.view_projection)?;
        let Some(batches) = session.prepare_vegetation_in_frustum(observers, density, &frustum)?
        else {
            self.release()?;
            return Ok(None);
        };
        self.render_prepared_lit(session.scene(), batches, textures, program, frame)
            .map(Some)
    }

    /// Draw independently prepared vegetation using the same lighting and
    /// material bindings as the live session. The batches may use a separate
    /// observer and frustum, such as a reflection capture camera.
    pub fn render_prepared_lit(
        &mut self,
        scene: &Scene,
        batches: crate::SceneVegetationBatches,
        textures: &mut crate::GlTextureDevice,
        program: &crate::GlMaterialProgram,
        frame: &crate::MaterialFrame,
    ) -> Result<GlVegetationFrame, String> {
        let result = (|| {
            program.bind_frame(frame)?;
            let pins = crate::gl_scene_renderer::prepare_scene_textures(
                scene,
                batches.batches.iter(),
                textures,
                program.is_depth(),
            )?;
            let result = self.draw_frame(scene, batches, |_, mesh, surface| {
                let keys = textures.bind_surface(
                    mesh,
                    if program.is_depth() {
                        surface.depth_textures()
                    } else {
                        surface
                    },
                )?;
                program.bind_surface(surface, keys)
            });
            textures.release_texture_pins(pins);
            result
        })();
        let cleanup = textures.unbind_surface();
        program.unbind();
        match result {
            Err(error) => Err(error),
            Ok(frame) => {
                cleanup?;
                Ok(frame)
            }
        }
    }

    fn draw_frame(
        &mut self,
        scene: &Scene,
        frame: crate::SceneVegetationBatches,
        mut bind_material: impl FnMut(u64, &Mesh, crate::RenderSurface) -> Result<(), String>,
    ) -> Result<GlVegetationFrame, String> {
        // Only the current draw plan needs GPU buffers. Release old species
        // before uploading newly visible ones, including after scene changes.
        let meshes = self
            .meshes
            .sync_retained(scene, frame.batches.iter().map(|b| b.mesh), [])?;
        self.instances.submit(&frame.batches)?;
        let sources = &self.meshes;
        let draws = self.draw.draw_batches(
            self.meshes.device(),
            self.instances.device(),
            &frame.batches,
            |key, range, material| {
                let mesh = sources.source(key.mesh).ok_or("Missing vegetation mesh")?;
                let surface = crate::resolve_render_surface(mesh, range.material, material);
                bind_material(key.mesh, mesh, surface)
            },
        )?;
        Ok(GlVegetationFrame {
            streaming: frame.streaming,
            culling: frame.culling,
            meshes,
            draws,
            memory: self.memory(),
        })
    }

    pub fn memory(&self) -> GlVegetationMemory {
        GlVegetationMemory {
            mesh_bytes: self.meshes.device().bytes(),
            instance_bytes: self.instances.device().bytes(),
            resident_meshes: self.meshes.len(),
        }
    }

    /// Release resources while the context is still current.
    pub fn release(&mut self) -> Result<(), String> {
        self.instances.release()?;
        self.meshes.clear();
        Ok(())
    }
}
