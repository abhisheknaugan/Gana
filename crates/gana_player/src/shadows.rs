//! Directional shadow submission for the standalone player.
use gana_runtime::{
    DirectionalShadow, GlDirectionalShadow, GlDrawApi, GlInstanceApi, GlMaterialApi,
    GlMaterialProgram, GlSceneRenderer, GlShadowApi, GlTextureApi, GlTextureDevice,
    GlVegetationRenderer, GlWorldView, MaterialFrame, PlaySession, RenderCamera, SceneTerrain,
};

pub enum ShadowSource<'a> {
    Scene(&'a gana_core::Scene),
    Session(&'a mut PlaySession),
}

pub struct PlayerShadows {
    api: GlShadowApi,
    textures: GlTextureApi,
    buffers: GlInstanceApi,
    draws: GlDrawApi,
    target: Option<GlDirectionalShadow>,
    depth: GlMaterialProgram,
    scene: GlSceneRenderer,
    terrain: SceneTerrain,
    vegetation: Option<GlVegetationRenderer>,
}

impl PlayerShadows {
    /// # Safety
    /// All APIs must refer to the current context through destruction.
    pub unsafe fn new(
        api: GlShadowApi,
        textures: GlTextureApi,
        buffers: GlInstanceApi,
        draws: GlDrawApi,
        material: GlMaterialApi,
    ) -> Result<Self, String> {
        Ok(Self {
            api,
            textures,
            buffers,
            draws,
            target: None,
            depth: unsafe { GlMaterialProgram::new_depth(material)? },
            scene: unsafe {
                GlSceneRenderer::new(buffers, draws, 128 * 1024 * 1024, 64 * 1024 * 1024)?
            },
            terrain: SceneTerrain::new(32)?,
            vegetation: None,
        })
    }

    pub fn render(
        &mut self,
        mut source: ShadowSource<'_>,
        camera: RenderCamera,
        frame: &MaterialFrame,
        textures: &mut GlTextureDevice,
    ) -> Result<Option<DirectionalShadow>, String> {
        let lighting = match &source {
            ShadowSource::Scene(scene) => scene.lighting,
            ShadowSource::Session(session) => session.scene().lighting,
        };
        if !lighting.shadows {
            return Ok(None);
        }
        let resolution = lighting.shadow_quality.resolution() as u32;
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.resolution() != resolution)
        {
            // Release the old map only after the replacement is complete.
            self.target =
                Some(unsafe { GlDirectionalShadow::new(self.api, self.textures, resolution)? });
        }
        let forward = camera.forward();
        let center = std::array::from_fn(|i| frame.eye[i] + forward[i] * 20.);
        let shadow =
            DirectionalShadow::camera_local(center, lighting.direction, 80., 200., resolution)?;
        let depth_frame = MaterialFrame {
            view_projection: shadow.clip,
            ..*frame
        };
        let mut view = camera.terrain_view(110., 2., 16, 65536)?;
        view.view_projection = shadow.clip;
        let target = self.target.as_ref().unwrap();
        target.render(|| {
            match &mut source {
                ShadowSource::Scene(scene) => {
                    self.scene.render_world(
                        scene,
                        &mut self.terrain,
                        view,
                        textures,
                        &self.depth,
                        &depth_frame,
                    )?;
                }
                ShadowSource::Session(session) => {
                    self.scene.render_world_filtered(
                        session.scene(),
                        &mut self.terrain,
                        GlWorldView {
                            terrain: view,
                            material: &depth_frame,
                        },
                        textures,
                        &self.depth,
                        |id| session.object_visible(id),
                    )?;
                    if session.scene().vegetation_profile.is_some() {
                        if self.vegetation.is_none() {
                            self.vegetation = Some(unsafe {
                                GlVegetationRenderer::new(
                                    self.buffers,
                                    self.draws,
                                    64 * 1024 * 1024,
                                    64 * 1024 * 1024,
                                )?
                            });
                        }
                        self.vegetation.as_mut().unwrap().render_lit(
                            session,
                            &[[f64::from(frame.eye[0]), f64::from(frame.eye[2])]],
                            |_, _| 1.,
                            textures,
                            &self.depth,
                            &depth_frame,
                        )?;
                    }
                }
            }
            Ok(())
        })?;
        target.bind_sampling();
        Ok(Some(shadow))
    }
}
