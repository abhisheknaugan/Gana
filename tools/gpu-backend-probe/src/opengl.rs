//! Windows reference renderer using Gana's production OpenGL material path.
use gana_core::{Mesh, MeshAsset, Scene, SceneObject, Transform};
use gana_runtime::{
    DirectionalShadow, GlDirectionalShadow, GlDrawApi, GlInstanceApi, GlMaterialApi,
    GlMaterialProgram, GlSceneRenderer, GlShadowApi, GlTextureApi, GlTextureDevice, MaterialFrame,
    RenderBatcher,
};
use gana_win32 as gl;
use std::{ffi::c_void, ptr};

unsafe fn load<T: Copy>(name: &[u8]) -> Result<T, String> {
    let p = unsafe { gl::wglGetProcAddress(name.as_ptr()) };
    if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
        return Err(format!(
            "OpenGL entry point {} unavailable",
            String::from_utf8_lossy(&name[..name.len() - 1])
        ));
    }
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of_val(&p));
    Ok(unsafe { std::mem::transmute_copy(&p) })
}
macro_rules! entry {
    ($name:literal, $ty:ty) => {
        unsafe { load::<$ty>(concat!($name, "\0").as_bytes())? }
    };
}

struct Context {
    window: isize,
    dc: isize,
    rc: isize,
}
impl Context {
    fn new() -> Result<Self, String> {
        let name: Vec<u16> = "GanaBackendProbe".encode_utf16().chain(Some(0)).collect();
        unsafe {
            let instance = gl::GetModuleHandleW(ptr::null());
            let class = gl::WndClass {
                style: 0x23,
                proc: Some(gl::DefWindowProcW),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: 0,
                menu_name: ptr::null(),
                class_name: name.as_ptr(),
            };
            if gl::RegisterClassW(&class) == 0 {
                return Err("Could not register OpenGL probe window".into());
            }
            let window = gl::CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                0x00cf0000,
                i32::MIN,
                i32::MIN,
                128,
                128,
                0,
                0,
                instance,
                ptr::null_mut(),
            );
            if window == 0 {
                return Err("Could not create OpenGL probe window".into());
            }
            let dc = gl::GetDC(window);
            if dc == 0 {
                gl::DestroyWindow(window);
                return Err("Could not acquire OpenGL DC".into());
            }
            let mut format: gl::PixelFormat = std::mem::zeroed();
            format.size = std::mem::size_of::<gl::PixelFormat>() as u16;
            format.version = 1;
            format.flags = 0x25;
            format.color_bits = 32;
            format.depth_bits = 24;
            let index = gl::ChoosePixelFormat(dc, &format);
            if index == 0 || gl::SetPixelFormat(dc, index, &format) == 0 {
                gl::ReleaseDC(window, dc);
                gl::DestroyWindow(window);
                return Err("Could not set OpenGL pixel format".into());
            }
            let rc = gl::wglCreateContext(dc);
            if rc == 0 || gl::wglMakeCurrent(dc, rc) == 0 {
                if rc != 0 {
                    gl::wglDeleteContext(rc);
                }
                gl::ReleaseDC(window, dc);
                gl::DestroyWindow(window);
                return Err("Could not create OpenGL context".into());
            }
            Ok(Self { window, dc, rc })
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            gl::wglMakeCurrent(0, 0);
            gl::wglDeleteContext(self.rc);
            gl::ReleaseDC(self.window, self.dc);
            gl::DestroyWindow(self.window);
        }
    }
}

fn apis() -> Result<(GlMaterialApi, GlInstanceApi, GlDrawApi, GlTextureApi), String> {
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    type One = unsafe extern "system" fn(u32);
    type GetIv = unsafe extern "system" fn(u32, u32, *mut i32);
    type Log = unsafe extern "system" fn(u32, i32, *mut i32, *mut u8);
    let material = GlMaterialApi {
        textures: GlTextureApi {
            gen_textures: gl::glGenTextures,
            delete_textures: gl::glDeleteTextures,
            bind_texture: gl::glBindTexture,
            tex_image_2d: gl::glTexImage2D,
            tex_parameter_i: gl::glTexParameteri,
            active_texture: entry!("glActiveTexture", One),
            get_error: gl::glGetError,
        },
        create_shader: entry!("glCreateShader", unsafe extern "system" fn(u32) -> u32),
        shader_source: entry!(
            "glShaderSource",
            unsafe extern "system" fn(u32, i32, *const *const u8, *const i32)
        ),
        compile_shader: entry!("glCompileShader", One),
        shader_iv: entry!("glGetShaderiv", GetIv),
        shader_log: entry!("glGetShaderInfoLog", Log),
        delete_shader: entry!("glDeleteShader", One),
        create_program: entry!("glCreateProgram", unsafe extern "system" fn() -> u32),
        attach_shader: entry!("glAttachShader", Bind),
        link_program: entry!("glLinkProgram", One),
        program_iv: entry!("glGetProgramiv", GetIv),
        program_log: entry!("glGetProgramInfoLog", Log),
        delete_program: entry!("glDeleteProgram", One),
        use_program: entry!("glUseProgram", One),
        uniform_location: entry!(
            "glGetUniformLocation",
            unsafe extern "system" fn(u32, *const u8) -> i32
        ),
        uniform_1i: entry!("glUniform1i", unsafe extern "system" fn(i32, i32)),
        uniform_1f: entry!("glUniform1f", unsafe extern "system" fn(i32, f32)),
        uniform_3fv: entry!(
            "glUniform3fv",
            unsafe extern "system" fn(i32, i32, *const f32)
        ),
        uniform_4fv: entry!(
            "glUniform4fv",
            unsafe extern "system" fn(i32, i32, *const f32)
        ),
        uniform_matrix_4fv: entry!(
            "glUniformMatrix4fv",
            unsafe extern "system" fn(i32, i32, u8, *const f32)
        ),
        get_error: gl::glGetError,
    };
    let bind_buffer = entry!("glBindBuffer", Bind);
    let buffers = GlInstanceApi {
        gen_buffers: entry!("glGenBuffers", Gen),
        delete_buffers: entry!("glDeleteBuffers", Delete),
        bind_buffer,
        buffer_data: entry!(
            "glBufferData",
            unsafe extern "system" fn(u32, isize, *const c_void, u32)
        ),
        buffer_sub_data: entry!(
            "glBufferSubData",
            unsafe extern "system" fn(u32, isize, isize, *const c_void)
        ),
        copy_buffer_sub_data: entry!(
            "glCopyBufferSubData",
            unsafe extern "system" fn(u32, u32, isize, isize, isize)
        ),
        get_error: gl::glGetError,
    };
    let draw = GlDrawApi {
        gen_vertex_arrays: entry!("glGenVertexArrays", Gen),
        delete_vertex_arrays: entry!("glDeleteVertexArrays", Delete),
        bind_vertex_array: entry!("glBindVertexArray", One),
        bind_buffer,
        vertex_attrib_pointer: entry!(
            "glVertexAttribPointer",
            unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void)
        ),
        enable_vertex_attrib_array: entry!("glEnableVertexAttribArray", One),
        vertex_attrib_divisor: entry!("glVertexAttribDivisor", Bind),
        draw_elements_instanced: entry!(
            "glDrawElementsInstanced",
            unsafe extern "system" fn(u32, i32, u32, *const c_void, i32)
        ),
        front_face: gl::glFrontFace,
        get_error: gl::glGetError,
    };
    let textures = GlTextureApi {
        gen_textures: gl::glGenTextures,
        delete_textures: gl::glDeleteTextures,
        bind_texture: gl::glBindTexture,
        tex_image_2d: gl::glTexImage2D,
        tex_parameter_i: gl::glTexParameteri,
        active_texture: entry!("glActiveTexture", One),
        get_error: gl::glGetError,
    };
    Ok((material, buffers, draw, textures))
}

pub struct Renderer {
    program: GlMaterialProgram,
    depth: GlMaterialProgram,
    shadow: GlDirectionalShadow,
    renderer: GlSceneRenderer,
    textures: GlTextureDevice,
    _context: Context,
}
impl Renderer {
    pub fn new() -> Result<Self, String> {
        let context = Context::new()?;
        let (material, buffers, draw, textures) = apis()?;
        let shadow_api = GlShadowApi {
            gen_framebuffers: entry!(
                "glGenFramebuffers",
                unsafe extern "system" fn(i32, *mut u32)
            ),
            delete_framebuffers: entry!(
                "glDeleteFramebuffers",
                unsafe extern "system" fn(i32, *const u32)
            ),
            bind_framebuffer: entry!("glBindFramebuffer", unsafe extern "system" fn(u32, u32)),
            framebuffer_texture_2d: entry!(
                "glFramebufferTexture2D",
                unsafe extern "system" fn(u32, u32, u32, u32, i32)
            ),
            check_framebuffer_status: entry!(
                "glCheckFramebufferStatus",
                unsafe extern "system" fn(u32) -> u32
            ),
            draw_buffer: gl::glDrawBuffer,
            read_buffer: gl::glReadBuffer,
            get_integer: gl::glGetIntegerv,
            get_boolean: gl::glGetBooleanv,
            is_enabled: gl::glIsEnabled,
            enable: gl::glEnable,
            disable: gl::glDisable,
            depth_mask: gl::glDepthMask,
            viewport: gl::glViewport,
            clear: gl::glClear,
        };
        unsafe {
            Ok(Self {
                program: GlMaterialProgram::new(material)?,
                depth: GlMaterialProgram::new_depth(material)?,
                shadow: GlDirectionalShadow::new(shadow_api, textures, 512)?,
                renderer: GlSceneRenderer::new(buffers, draw, 1 << 20, 1 << 20)?,
                textures: GlTextureDevice::new(textures, 1 << 20),
                _context: context,
            })
        }
    }
    pub fn render(
        &mut self,
        mesh: &Mesh,
        frame: &MaterialFrame,
        size: u32,
        shadow: Option<DirectionalShadow>,
    ) -> Result<Vec<u8>, String> {
        let mut scene = Scene::default();
        let id = scene.add_asset(MeshAsset::new("Backend probe".into(), mesh.clone())?)?;
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Backend probe".into(),
            transform: Transform::default(),
        });
        let batches = RenderBatcher::default().build(&scene, frame.eye, |_| true, 128)?;
        unsafe {
            gl::glViewport(0, 0, size as i32, size as i32);
            gl::glDisable(0x8db9);
            gl::glDisable(0x0be2);
            gl::glDisable(0x0b44);
            gl::glEnable(0x0b71);
            gl::glClearColor(0., 0., 0., 1.);
            gl::glClear(0x4000 | 0x0100);
        }
        self.textures.begin_frame();
        if let Some(shadow) = shadow {
            let depth_frame = MaterialFrame {
                view_projection: shadow.clip,
                ..*frame
            };
            self.shadow.render(|| {
                self.renderer.render(
                    &scene,
                    &batches,
                    &mut self.textures,
                    &self.depth,
                    &depth_frame,
                )
            })?;
            self.shadow.bind_sampling();
        }
        self.program.set_directional_shadow(shadow);
        self.renderer
            .render(&scene, &batches, &mut self.textures, &self.program, frame)?;
        let row_bytes = size as usize * 4;
        let mut pixels = vec![0u8; row_bytes * size as usize];
        unsafe {
            gl::glReadPixels(
                0,
                0,
                size as i32,
                size as i32,
                0x1908,
                0x1401,
                pixels.as_mut_ptr().cast(),
            );
            let error = gl::glGetError();
            if error != 0 {
                return Err(format!("OpenGL readback error 0x{error:04x}"));
            }
        }
        // OpenGL reads bottom-up. wgpu texture copies are top-down.
        let mut flipped = Vec::with_capacity(pixels.len());
        for row in pixels.chunks_exact(row_bytes).rev() {
            flipped.extend_from_slice(row);
        }
        Ok(flipped)
    }
}
