//! Fullscreen OpenGL tone mapping from an HDR render target.
use crate::{gl_material_program::compile_gl_program, GlHdrTarget, GlMaterialApi, ToneMapper};
use std::{marker::PhantomData, rc::Rc};

#[derive(Clone, Copy)]
pub struct GlToneMapApi {
    pub program: GlMaterialApi,
    pub gen_vertex_arrays: unsafe extern "system" fn(i32, *mut u32),
    pub delete_vertex_arrays: unsafe extern "system" fn(i32, *const u32),
    pub bind_vertex_array: unsafe extern "system" fn(u32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub draw_arrays: unsafe extern "system" fn(u32, i32, i32),
    pub is_enabled: unsafe extern "system" fn(u32) -> u8,
    pub enable: unsafe extern "system" fn(u32),
    pub disable: unsafe extern "system" fn(u32),
    pub get_integer_v: unsafe extern "system" fn(u32, *mut i32),
    pub get_boolean_v: unsafe extern "system" fn(u32, *mut u8),
    pub color_mask: unsafe extern "system" fn(u8, u8, u8, u8),
}

pub struct GlToneMapper {
    api: GlToneMapApi,
    program: u32,
    vao: u32,
    exposure: i32,
    encode_srgb: i32,
    _thread: PhantomData<Rc<()>>,
}

impl GlToneMapper {
    /// # Safety
    /// The API must belong to the current context, which must remain current
    /// on this thread throughout use and destruction.
    pub unsafe fn new(api: GlToneMapApi) -> Result<Self, String> {
        let program = compile_gl_program(
            api.program,
            include_str!("../shaders/tone_map.vert"),
            include_str!("../shaders/tone_map.frag"),
        )?;
        let mut vao = 0;
        let mut locations = [0; 3];
        unsafe {
            (api.gen_vertex_arrays)(1, &mut vao);
            for (location, name) in
                locations
                    .iter_mut()
                    .zip([c"hdr_image", c"exposure", c"encode_srgb"])
            {
                *location = (api.program.uniform_location)(program, name.as_ptr().cast());
            }
        }
        let error = unsafe { (api.program.get_error)() };
        if vao == 0 || locations.iter().any(|v| *v < 0) || error != 0 {
            unsafe {
                if vao != 0 {
                    (api.delete_vertex_arrays)(1, &vao);
                }
                (api.program.delete_program)(program);
            }
            return Err(format!(
                "Tone map initialization failed, OpenGL error 0x{error:04x}"
            ));
        }
        unsafe {
            (api.program.use_program)(program);
            (api.program.uniform_1i)(locations[0], 0);
            (api.program.use_program)(0);
        }
        Ok(Self {
            api,
            program,
            vao,
            exposure: locations[1],
            encode_srgb: locations[2],
            _thread: PhantomData,
        })
    }

    /// Composite into the currently bound output framebuffer and viewport.
    /// Call GlHdrTarget::end first. Set encode_srgb false when framebuffer
    /// sRGB conversion is enabled. Restores the prior program, VAO, active
    /// texture, unit-zero texture binding, color mask and depth, blend,
    /// scissor, stencil, cull and rasterizer-discard enables.
    pub fn composite(
        &self,
        target: &GlHdrTarget,
        mapper: ToneMapper,
        encode_srgb: bool,
    ) -> Result<(), String> {
        let texture = target
            .color_texture()
            .ok_or("HDR target is not allocated")?;
        let error = unsafe { (self.api.program.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let states = [0x0b71, 0x0be2, 0x0c11, 0x0b90, 0x0b44, 0x8c89];
        let mut enabled = [0; 6];
        let mut color_mask = [0; 4];
        let mut active_texture = 0;
        let mut texture_zero_binding = 0;
        let mut previous_program = 0;
        let mut previous_vao = 0;
        unsafe {
            (self.api.get_integer_v)(0x84e0, &mut active_texture);
            (self.api.get_integer_v)(0x8b8d, &mut previous_program);
            (self.api.get_integer_v)(0x85b5, &mut previous_vao);
            (self.api.active_texture)(0x84c0);
            (self.api.get_integer_v)(0x8069, &mut texture_zero_binding);
            (self.api.get_boolean_v)(0x0c23, color_mask.as_mut_ptr());
            (self.api.color_mask)(1, 1, 1, 1);
            for (i, state) in states.into_iter().enumerate() {
                enabled[i] = (self.api.is_enabled)(state);
                (self.api.disable)(state);
            }
            (self.api.program.use_program)(self.program);
            (self.api.program.uniform_1f)(self.exposure, mapper.exposure());
            (self.api.program.uniform_1i)(self.encode_srgb, i32::from(encode_srgb));
            (self.api.active_texture)(0x84c0);
            (self.api.bind_texture)(0x0de1, texture);
            (self.api.bind_vertex_array)(self.vao);
            (self.api.draw_arrays)(0x0004, 0, 3);
            (self.api.bind_vertex_array)(previous_vao as u32);
            (self.api.bind_texture)(0x0de1, texture_zero_binding as u32);
            (self.api.program.use_program)(previous_program as u32);
            (self.api.active_texture)(active_texture as u32);
            (self.api.color_mask)(color_mask[0], color_mask[1], color_mask[2], color_mask[3]);
            for (i, state) in states.into_iter().enumerate() {
                if enabled[i] != 0 {
                    (self.api.enable)(state);
                }
            }
        }
        let error = unsafe { (self.api.program.get_error)() };
        if error == 0 {
            Ok(())
        } else {
            Err(format!("Tone map draw error 0x{error:04x}"))
        }
    }
}

impl Drop for GlToneMapper {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_vertex_arrays)(1, &self.vao);
            (self.api.program.delete_program)(self.program);
        }
    }
}
