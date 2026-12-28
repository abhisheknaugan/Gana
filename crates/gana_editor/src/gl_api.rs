//! OpenGL entry points shared by editor rendering and GPU checks.
use crate::native::wglGetProcAddress;
use gana_runtime::{
    GlDrawApi, GlHdrTargetApi, GlInstanceApi, GlMaterialApi, GlTextureApi, GlToneMapApi,
};
use std::ffi::c_void;

pub(crate) unsafe fn load<T: Copy>(name: &'static [u8]) -> Result<T, String> {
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

pub(crate) unsafe fn apis() -> Result<(GlHdrTargetApi, GlToneMapApi), String> {
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    type AttachTexture = unsafe extern "system" fn(u32, u32, u32, u32, i32);
    type Check = unsafe extern "system" fn(u32) -> u32;
    type Storage = unsafe extern "system" fn(u32, u32, i32, i32);
    type AttachBuffer = unsafe extern "system" fn(u32, u32, u32, u32);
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

    let target = GlHdrTargetApi {
        gen_framebuffers: gl!("glGenFramebuffers", Gen),
        delete_framebuffers: gl!("glDeleteFramebuffers", Delete),
        bind_framebuffer: gl!("glBindFramebuffer", Bind),
        framebuffer_texture_2d: gl!("glFramebufferTexture2D", AttachTexture),
        check_framebuffer_status: gl!("glCheckFramebufferStatus", Check),
        gen_renderbuffers: gl!("glGenRenderbuffers", Gen),
        delete_renderbuffers: gl!("glDeleteRenderbuffers", Delete),
        bind_renderbuffer: gl!("glBindRenderbuffer", Bind),
        renderbuffer_storage: gl!("glRenderbufferStorage", Storage),
        framebuffer_renderbuffer: gl!("glFramebufferRenderbuffer", AttachBuffer),
        gen_textures: crate::native::glGenTextures,
        delete_textures: crate::native::glDeleteTextures,
        bind_texture: crate::native::glBindTexture,
        tex_image_2d: crate::native::glTexImage2D,
        tex_parameter_i: crate::native::glTexParameteri,
        viewport: crate::native::glViewport,
        get_error: crate::native::glGetError,
    };
    let material = GlMaterialApi {
        textures: GlTextureApi {
            gen_textures: crate::native::glGenTextures,
            delete_textures: crate::native::glDeleteTextures,
            bind_texture: crate::native::glBindTexture,
            tex_image_2d: crate::native::glTexImage2D,
            tex_parameter_i: crate::native::glTexParameteri,
            active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
            get_error: crate::native::glGetError,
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
        get_error: crate::native::glGetError,
    };
    let mapper = GlToneMapApi {
        program: material,
        gen_vertex_arrays: gl!("glGenVertexArrays", Gen),
        delete_vertex_arrays: gl!("glDeleteVertexArrays", Delete),
        bind_vertex_array: gl!("glBindVertexArray", unsafe extern "system" fn(u32)),
        active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
        bind_texture: gl!("glBindTexture", Bind),
        draw_arrays: crate::native::glDrawArrays,
        is_enabled: crate::native::glIsEnabled,
        enable: crate::native::glEnable,
        disable: crate::native::glDisable,
        get_integer_v: crate::native::glGetIntegerv,
        get_boolean_v: crate::native::glGetBooleanv,
        color_mask: crate::native::glColorMask,
    };
    Ok((target, mapper))
}

pub(crate) unsafe fn draw_apis() -> Result<(GlInstanceApi, GlDrawApi, GlTextureApi), String> {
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
        get_error: crate::native::glGetError,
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
        front_face: crate::native::glFrontFace,
        get_error: crate::native::glGetError,
    };
    let textures = GlTextureApi {
        gen_textures: crate::native::glGenTextures,
        delete_textures: crate::native::glDeleteTextures,
        bind_texture: crate::native::glBindTexture,
        tex_image_2d: crate::native::glTexImage2D,
        tex_parameter_i: crate::native::glTexParameteri,
        active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
        get_error: crate::native::glGetError,
    };
    Ok((buffers, draw, textures))
}
