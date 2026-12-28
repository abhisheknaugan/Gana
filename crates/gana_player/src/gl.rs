use gana_runtime::{GlDrawApi, GlInstanceApi, GlMaterialApi, GlTextureApi};
use gana_win32 as native;
use native::wglGetProcAddress;
use std::ffi::c_void;

unsafe fn load<T: Copy>(name: &'static [u8]) -> Result<T, String> {
    let pointer = unsafe { wglGetProcAddress(name.as_ptr()) };
    if pointer.is_null() || (pointer as usize) <= 3 || pointer as usize == usize::MAX {
        return Err(format!(
            "OpenGL 3.3 entry point {} is unavailable",
            String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
        ));
    }
    if std::mem::size_of::<T>() != std::mem::size_of_val(&pointer) {
        return Err("OpenGL function pointer size is incompatible".into());
    }
    Ok(unsafe { std::mem::transmute_copy::<*const c_void, T>(&pointer) })
}

macro_rules! gl {
    ($name:literal, $ty:ty) => {
        unsafe { load::<$ty>(concat!($name, "\0").as_bytes())? }
    };
}

/// # Safety
/// The player OpenGL context must be current when using the entry point.
pub unsafe fn virtual_sub_image() -> Result<gana_runtime::GlTexSubImage2D, String> {
    Ok(gl!("glTexSubImage2D", gana_runtime::GlTexSubImage2D))
}

/// # Safety
/// The player OpenGL context must be current through use and destruction.
pub unsafe fn cluster_api() -> Result<gana_runtime::GlClusterApi, String> {
    Ok(gana_runtime::GlClusterApi {
        gen_buffers: gl!("glGenBuffers", unsafe extern "system" fn(i32, *mut u32)),
        delete_buffers: gl!(
            "glDeleteBuffers",
            unsafe extern "system" fn(i32, *const u32)
        ),
        bind_buffer: gl!("glBindBuffer", unsafe extern "system" fn(u32, u32)),
        buffer_data: gl!(
            "glBufferData",
            unsafe extern "system" fn(u32, isize, *const c_void, u32)
        ),
        buffer_sub_data: gl!(
            "glBufferSubData",
            unsafe extern "system" fn(u32, isize, isize, *const c_void)
        ),
        gen_textures: native::glGenTextures,
        delete_textures: native::glDeleteTextures,
        bind_texture: native::glBindTexture,
        tex_buffer: gl!("glTexBuffer", unsafe extern "system" fn(u32, u32, u32)),
        active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
        get_integer: native::glGetIntegerv,
        get_error: native::glGetError,
    })
}

/// # Safety
/// The player OpenGL context must remain current through timer destruction.
pub unsafe fn frame_timer_api() -> Result<gana_runtime::GlFrameTimerApi, String> {
    Ok(gana_runtime::GlFrameTimerApi {
        gen_queries: gl!("glGenQueries", unsafe extern "system" fn(i32, *mut u32)),
        delete_queries: gl!(
            "glDeleteQueries",
            unsafe extern "system" fn(i32, *const u32)
        ),
        begin_query: gl!("glBeginQuery", unsafe extern "system" fn(u32, u32)),
        end_query: gl!("glEndQuery", unsafe extern "system" fn(u32)),
        get_query_u32: gl!(
            "glGetQueryObjectuiv",
            unsafe extern "system" fn(u32, u32, *mut u32)
        ),
        get_query_u64: gl!(
            "glGetQueryObjectui64v",
            unsafe extern "system" fn(u32, u32, *mut u64)
        ),
        get_error: native::glGetError,
    })
}

/// # Safety
/// The current context must outlive the timestamp query objects.
pub unsafe fn timestamp_api() -> Result<crate::pass_timer::TimestampApi, String> {
    Ok(crate::pass_timer::TimestampApi {
        gen: gl!("glGenQueries", unsafe extern "system" fn(i32, *mut u32)),
        delete: gl!(
            "glDeleteQueries",
            unsafe extern "system" fn(i32, *const u32)
        ),
        counter: gl!("glQueryCounter", unsafe extern "system" fn(u32, u32)),
        query: gl!(
            "glGetQueryiv",
            unsafe extern "system" fn(u32, u32, *mut i32)
        ),
        available: gl!(
            "glGetQueryObjectuiv",
            unsafe extern "system" fn(u32, u32, *mut u32)
        ),
        result: gl!(
            "glGetQueryObjectui64v",
            unsafe extern "system" fn(u32, u32, *mut u64)
        ),
        error: native::glGetError,
    })
}
pub unsafe fn shadow_api() -> Result<gana_runtime::GlShadowApi, String> {
    Ok(gana_runtime::GlShadowApi {
        gen_framebuffers: gl!(
            "glGenFramebuffers",
            unsafe extern "system" fn(i32, *mut u32)
        ),
        delete_framebuffers: gl!(
            "glDeleteFramebuffers",
            unsafe extern "system" fn(i32, *const u32)
        ),
        bind_framebuffer: gl!("glBindFramebuffer", unsafe extern "system" fn(u32, u32)),
        framebuffer_texture_2d: gl!(
            "glFramebufferTexture2D",
            unsafe extern "system" fn(u32, u32, u32, u32, i32)
        ),
        check_framebuffer_status: gl!(
            "glCheckFramebufferStatus",
            unsafe extern "system" fn(u32) -> u32
        ),
        draw_buffer: native::glDrawBuffer,
        read_buffer: native::glReadBuffer,
        get_integer: native::glGetIntegerv,
        get_boolean: native::glGetBooleanv,
        is_enabled: native::glIsEnabled,
        enable: native::glEnable,
        disable: native::glDisable,
        depth_mask: native::glDepthMask,
        viewport: native::glViewport,
        scissor: native::glScissor,
        clear: native::glClear,
    })
}
pub unsafe fn material_api() -> Result<GlMaterialApi, String> {
    type CreateShader = unsafe extern "system" fn(u32) -> u32;
    type ShaderSource = unsafe extern "system" fn(u32, i32, *const *const u8, *const i32);
    type CompileShader = unsafe extern "system" fn(u32);
    type ShaderIv = unsafe extern "system" fn(u32, u32, *mut i32);
    type ShaderLog = unsafe extern "system" fn(u32, i32, *mut i32, *mut u8);
    type DeleteShader = unsafe extern "system" fn(u32);
    type CreateProgram = unsafe extern "system" fn() -> u32;
    type AttachShader = unsafe extern "system" fn(u32, u32);
    type LinkProgram = unsafe extern "system" fn(u32);
    type ProgramIv = unsafe extern "system" fn(u32, u32, *mut i32);
    type ProgramLog = unsafe extern "system" fn(u32, i32, *mut i32, *mut u8);
    type DeleteProgram = unsafe extern "system" fn(u32);
    type UseProgram = unsafe extern "system" fn(u32);
    type UniformLocation = unsafe extern "system" fn(u32, *const u8) -> i32;
    type UniformI = unsafe extern "system" fn(i32, i32);
    type UniformF = unsafe extern "system" fn(i32, f32);
    type Uniform3 = unsafe extern "system" fn(i32, i32, *const f32);
    type Uniform4 = unsafe extern "system" fn(i32, i32, *const f32);
    type UniformMatrix = unsafe extern "system" fn(i32, i32, u8, *const f32);

    let material = GlMaterialApi {
        textures: GlTextureApi {
            gen_textures: native::glGenTextures,
            delete_textures: native::glDeleteTextures,
            bind_texture: native::glBindTexture,
            tex_image_2d: native::glTexImage2D,
            tex_parameter_i: native::glTexParameteri,
            active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
            get_error: native::glGetError,
        },
        create_shader: gl!("glCreateShader", CreateShader),
        shader_source: gl!("glShaderSource", ShaderSource),
        compile_shader: gl!("glCompileShader", CompileShader),
        shader_iv: gl!("glGetShaderiv", ShaderIv),
        shader_log: gl!("glGetShaderInfoLog", ShaderLog),
        delete_shader: gl!("glDeleteShader", DeleteShader),
        create_program: gl!("glCreateProgram", CreateProgram),
        attach_shader: gl!("glAttachShader", AttachShader),
        link_program: gl!("glLinkProgram", LinkProgram),
        program_iv: gl!("glGetProgramiv", ProgramIv),
        program_log: gl!("glGetProgramInfoLog", ProgramLog),
        delete_program: gl!("glDeleteProgram", DeleteProgram),
        use_program: gl!("glUseProgram", UseProgram),
        uniform_location: gl!("glGetUniformLocation", UniformLocation),
        uniform_1i: gl!("glUniform1i", UniformI),
        uniform_1f: gl!("glUniform1f", UniformF),
        uniform_3fv: gl!("glUniform3fv", Uniform3),
        uniform_4fv: gl!("glUniform4fv", Uniform4),
        uniform_matrix_4fv: gl!("glUniformMatrix4fv", UniformMatrix),
        get_error: native::glGetError,
    };
    Ok(material)
}
pub unsafe fn draw_apis() -> Result<(GlInstanceApi, GlDrawApi, GlTextureApi), String> {
    type GenBuffers = unsafe extern "system" fn(i32, *mut u32);
    type DeleteBuffers = unsafe extern "system" fn(i32, *const u32);
    type BindBuffer = unsafe extern "system" fn(u32, u32);
    type BufferData = unsafe extern "system" fn(u32, isize, *const c_void, u32);
    type BufferSubData = unsafe extern "system" fn(u32, isize, isize, *const c_void);
    type CopyBufferSubData = unsafe extern "system" fn(u32, u32, isize, isize, isize);
    let buffers = GlInstanceApi {
        gen_buffers: gl!("glGenBuffers", GenBuffers),
        delete_buffers: gl!("glDeleteBuffers", DeleteBuffers),
        bind_buffer: gl!("glBindBuffer", BindBuffer),
        buffer_data: gl!("glBufferData", BufferData),
        buffer_sub_data: gl!("glBufferSubData", BufferSubData),
        copy_buffer_sub_data: gl!("glCopyBufferSubData", CopyBufferSubData),
        get_error: native::glGetError,
    };
    let draw = GlDrawApi {
        gen_vertex_arrays: gl!(
            "glGenVertexArrays",
            unsafe extern "system" fn(i32, *mut u32)
        ),
        delete_vertex_arrays: gl!(
            "glDeleteVertexArrays",
            unsafe extern "system" fn(i32, *const u32)
        ),
        bind_vertex_array: gl!("glBindVertexArray", unsafe extern "system" fn(u32)),
        bind_buffer: gl!("glBindBuffer", BindBuffer),
        vertex_attrib_pointer: gl!(
            "glVertexAttribPointer",
            unsafe extern "system" fn(u32, i32, u32, u8, i32, *const c_void)
        ),
        enable_vertex_attrib_array: gl!(
            "glEnableVertexAttribArray",
            unsafe extern "system" fn(u32)
        ),
        vertex_attrib_divisor: gl!("glVertexAttribDivisor", unsafe extern "system" fn(u32, u32)),
        draw_elements_instanced: gl!(
            "glDrawElementsInstanced",
            unsafe extern "system" fn(u32, i32, u32, *const c_void, i32)
        ),
        front_face: native::glFrontFace,
        get_error: native::glGetError,
    };
    let textures = GlTextureApi {
        gen_textures: native::glGenTextures,
        delete_textures: native::glDeleteTextures,
        bind_texture: native::glBindTexture,
        tex_image_2d: native::glTexImage2D,
        tex_parameter_i: native::glTexParameteri,
        active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
        get_error: native::glGetError,
    };
    Ok((buffers, draw, textures))
}

pub unsafe fn use_fixed_pipeline() -> Result<(), String> {
    let use_program = gl!("glUseProgram", unsafe extern "system" fn(u32));
    unsafe { use_program(0) };
    Ok(())
}

/// Draw the same camera-oriented atmosphere used by the editor.
///
/// # Safety
/// The player context must be current with its viewport set and depth enabled.
pub unsafe fn draw_sky(
    sky: &mut Option<gana_runtime::GlSkyProgram>,
    api: GlMaterialApi,
    camera: gana_runtime::RenderCamera,
    light: gana_core::SceneLighting,
) -> Result<(), String> {
    if !light.environment.background {
        return Ok(());
    }
    if sky.is_none() {
        *sky = Some(unsafe { gana_runtime::GlSkyProgram::new(api)? });
    }
    let sky = sky.as_ref().expect("initialized sky");
    unsafe {
        native::glDisable(0x0b71);
        native::glDepthMask(0);
        sky.bind(camera, light, false);
        native::glBegin(0x0007);
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            native::glVertex3f(x, y, 0.);
        }
        native::glEnd();
        sky.unbind();
        native::glDepthMask(1);
        native::glEnable(0x0b71);
    }
    Ok(())
}
