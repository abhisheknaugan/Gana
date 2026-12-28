//! Static, scene-authored reflection capture for the Windows player.
use gana_core::{Scene, SceneReflectionProbe};
use gana_runtime::{
    GlHdrTargetApi, GlMaterialApi, GlMaterialProgram, GlReflectionProbe, GlSceneRenderer,
    GlSkyProgram, GlTextureDevice, MaterialLightSelector, SceneTerrain,
};
use gana_win32 as gl;
use std::{ffi::c_void, rc::Rc};

unsafe fn target_api() -> Result<GlHdrTargetApi, String> {
    unsafe fn load<T: Copy>(name: &'static [u8]) -> Result<T, String> {
        let pointer = unsafe { gl::wglGetProcAddress(name.as_ptr()) };
        if pointer.is_null()
            || pointer as usize <= 3
            || pointer as usize == usize::MAX
            || std::mem::size_of::<T>() != std::mem::size_of::<*const c_void>()
        {
            return Err("Missing OpenGL framebuffer entry point".into());
        }
        Ok(unsafe { std::mem::transmute_copy(&pointer) })
    }
    macro_rules! entry {
        ($name:literal, $ty:ty) => {
            unsafe { load::<$ty>(concat!($name, "\0").as_bytes())? }
        };
    }
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    Ok(GlHdrTargetApi {
        gen_framebuffers: entry!("glGenFramebuffers", Gen),
        delete_framebuffers: entry!("glDeleteFramebuffers", Delete),
        bind_framebuffer: entry!("glBindFramebuffer", Bind),
        framebuffer_texture_2d: entry!(
            "glFramebufferTexture2D",
            unsafe extern "system" fn(u32, u32, u32, u32, i32)
        ),
        check_framebuffer_status: entry!(
            "glCheckFramebufferStatus",
            unsafe extern "system" fn(u32) -> u32
        ),
        gen_renderbuffers: entry!("glGenRenderbuffers", Gen),
        delete_renderbuffers: entry!("glDeleteRenderbuffers", Delete),
        bind_renderbuffer: entry!("glBindRenderbuffer", Bind),
        renderbuffer_storage: entry!(
            "glRenderbufferStorage",
            unsafe extern "system" fn(u32, u32, i32, i32)
        ),
        framebuffer_renderbuffer: entry!(
            "glFramebufferRenderbuffer",
            unsafe extern "system" fn(u32, u32, u32, u32)
        ),
        gen_textures: gl::glGenTextures,
        delete_textures: gl::glDeleteTextures,
        bind_texture: gl::glBindTexture,
        tex_image_2d: gl::glTexImage2D,
        tex_parameter_i: gl::glTexParameteri,
        viewport: gl::glViewport,
        get_error: gl::glGetError,
    })
}

#[derive(Default)]
pub struct PlayerReflectionProbe {
    attempted: Option<SceneReflectionProbe>,
}

impl PlayerReflectionProbe {
    /// Capture once when authored settings change. Failure leaves the regular
    /// environment active and is reported once until settings change.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    pub unsafe fn update(
        &mut self,
        scene: &Scene,
        output: [u32; 2],
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        if self.attempted == scene.reflection_probe {
            return Ok(());
        }
        self.attempted = scene.reflection_probe;
        program.set_reflection_probe(None)?;
        let Some(settings) = scene.reflection_probe else {
            return Ok(());
        };
        let result: Result<(), String> = (|| {
            settings.validate()?;
            let mut max_side = 0;
            unsafe { gl::glGetIntegerv(0x0d33, &mut max_side) };
            if max_side <= 0 || settings.face_size * 3 > max_side as u32 {
                return Err("Reflection atlas exceeds the device texture size".into());
            }
            let probe = Rc::new(unsafe {
                GlReflectionProbe::new(target_api()?, settings.into(), 512 * 1024 * 1024)?
            });
            let capture_program = unsafe { GlMaterialProgram::new(api)? };
            let mut sky = None;
            let mut terrain = SceneTerrain::with_frame_budgets(64, 256, 1024)?;
            let mut lights = MaterialLightSelector::default();
            probe.capture(
                output,
                || {
                    let color = scene.lighting.environment.ground;
                    unsafe {
                        gl::glClearColor(color[0], color[1], color[2], 1.);
                        gl::glEnable(0x0b71);
                        gl::glClear(0x4100);
                    }
                    Ok(())
                },
                |_, camera| {
                    if scene.lighting.environment.background {
                        if sky.is_none() {
                            sky = Some(unsafe { GlSkyProgram::new(api)? });
                        }
                        let sky = sky.as_ref().expect("initialized sky");
                        unsafe {
                            gl::glDisable(0x0b71);
                            gl::glDepthMask(0);
                            let mut lighting = scene.lighting;
                            lighting.exposure = 0.;
                            sky.bind(camera, lighting, true);
                            gl::glBegin(7);
                            for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                                gl::glVertex3f(x, y, 0.);
                            }
                            gl::glEnd();
                            sky.unbind();
                            gl::glDepthMask(1);
                            gl::glEnable(0x0b71);
                        }
                    }
                    let frame = camera.scene_material_frame(scene, &mut lights)?;
                    let view = camera.terrain_view(settings.clip[1], 2., 256, 65536)?;
                    renderer.render_world(
                        scene,
                        &mut terrain,
                        view,
                        textures,
                        &capture_program,
                        &frame,
                    )?;
                    Ok(())
                },
            )?;
            program.set_reflection_probe(Some(probe))?;
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("Reflection probe capture unavailable: {error}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn authored_probe_is_captured_once_and_removed() {
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let (buffers, draws, textures) = crate::gl::draw_apis().unwrap();
            let program = GlMaterialProgram::new(api).unwrap();
            let mut renderer = GlSceneRenderer::new(buffers, draws, 1_000_000, 1_000_000).unwrap();
            let mut textures = GlTextureDevice::new(textures, 1_000_000);
            let mut scene = Scene {
                reflection_probe: Some(SceneReflectionProbe::default()),
                ..Default::default()
            };
            let field = gana_core::HeightField::flat(65, 65, 1., 4.).unwrap();
            let mesh = scene
                .add_asset(
                    gana_core::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap(),
                )
                .unwrap();
            scene.terrains.push(gana_core::TerrainAsset { mesh, field });
            scene.objects.push(gana_core::SceneObject {
                id: 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Terrain".into(),
                transform: Default::default(),
            });
            scene.lighting.environment.background = true;
            let mut player = PlayerReflectionProbe::default();
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            let probe = program
                .set_reflection_probe(None)
                .unwrap()
                .expect("captured probe");
            assert!(probe.texture().is_some());
            program.set_reflection_probe(Some(probe.clone())).unwrap();
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            let same = program.set_reflection_probe(None).unwrap().unwrap();
            assert!(Rc::ptr_eq(&probe, &same));
            program.set_reflection_probe(Some(same)).unwrap();
            scene.reflection_probe = None;
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            assert!(program.set_reflection_probe(None).unwrap().is_none());
        }
    }
}
