//! Player scene passes, including restoration of the caller's GL state.
use gana_runtime::{
    GlMaterialProgram, GlScenePass, GlSceneRenderer, GlSceneVirtualTextures, GlTextureDevice,
    GlVirtualTextureFrame, GlVirtualWorldView, SceneTerrain,
};
use gana_win32 as gl;

type BlendSeparate = unsafe extern "system" fn(u32, u32, u32, u32);

struct SceneState {
    blend: bool,
    depth_write: u8,
    factors: [i32; 4],
    blend_separate: BlendSeparate,
    restored: bool,
}

impl SceneState {
    /// The current player context must remain current until this guard is dropped.
    unsafe fn capture() -> Result<Self, String> {
        let pointer = unsafe { gl::wglGetProcAddress(c"glBlendFuncSeparate".as_ptr().cast()) };
        if pointer.is_null() || pointer as usize <= 3 || pointer as usize == usize::MAX {
            return Err("OpenGL separate blend factors are unavailable".into());
        }
        let blend_separate =
            unsafe { std::mem::transmute::<*const std::ffi::c_void, BlendSeparate>(pointer) };
        let mut depth_write = 0;
        let mut factors = [0; 4];
        unsafe {
            gl::glGetBooleanv(0x0b72, &mut depth_write);
            for (name, value) in [0x80c9, 0x80c8, 0x80cb, 0x80ca]
                .into_iter()
                .zip(&mut factors)
            {
                gl::glGetIntegerv(name, value);
            }
        }
        Ok(Self {
            blend: unsafe { gl::glIsEnabled(0x0be2) != 0 },
            depth_write,
            factors,
            blend_separate,
            restored: false,
        })
    }

    fn transition(&mut self, pass: GlScenePass) -> Result<(), String> {
        unsafe {
            match pass {
                GlScenePass::Opaque => {
                    self.restored = false;
                    gl::glDisable(0x0be2);
                    gl::glDepthMask(1);
                }
                GlScenePass::Transparent => {
                    gl::glEnable(0x0be2);
                    gl::glDepthMask(0);
                    (self.blend_separate)(0x0302, 0x0303, 1, 0x0303);
                }
                GlScenePass::Restore => self.restore(),
            }
        }
        Ok(())
    }

    unsafe fn restore(&mut self) {
        if self.restored {
            return;
        }
        unsafe {
            if self.blend {
                gl::glEnable(0x0be2);
            } else {
                gl::glDisable(0x0be2);
            }
            gl::glDepthMask(self.depth_write);
            let [sr, dr, sa, da] = self.factors.map(|v| v as u32);
            (self.blend_separate)(sr, dr, sa, da);
        }
        self.restored = true;
    }
}

impl Drop for SceneState {
    fn drop(&mut self) {
        unsafe { self.restore() }
    }
}

/// Draw the player's visible world using the same ordering with or without HLOD
/// and virtual textures. Shadow and reflection passes keep their own state.
#[allow(clippy::too_many_arguments)]
pub fn present(
    renderer: &mut GlSceneRenderer,
    scene: &gana_core::Scene,
    terrain: &mut SceneTerrain,
    view: GlVirtualWorldView<'_>,
    textures: &mut GlTextureDevice,
    virtual_textures: Option<&mut GlSceneVirtualTextures>,
    program: &GlMaterialProgram,
    forward: [f32; 3],
    visible: impl FnMut(u64) -> bool,
) -> Result<GlVirtualTextureFrame, String> {
    terrain.prepare_automatic_seams(scene)?;
    unsafe {
        program.configure_water_capture(gl::glCopyTexSubImage2D, gl::glGetIntegerv);
    }
    let mut state = unsafe { SceneState::capture()? };
    let (_, streaming) = renderer.render_world_presented(
        scene,
        terrain,
        view,
        virtual_textures,
        textures,
        program,
        forward,
        visible,
        |pass| state.transition(pass),
    )?;
    Ok(streaming)
}
