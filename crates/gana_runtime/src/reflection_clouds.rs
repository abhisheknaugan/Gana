//! A shared directional lookup for the procedural sky's cloud field.
//! The field is independent of weather and lighting, so it is generated once.

pub const REFLECTION_CLOUD_WIDTH: u32 = 256;
pub const REFLECTION_CLOUD_HEIGHT: u32 = 128;
pub const REFLECTION_CLOUD_UNIT: u32 = 15;

/// Context-owned directional cloud field shared by material renderers.
pub struct GlReflectionClouds {
    api: crate::GlTextureApi,
    texture: u32,
}
impl GlReflectionClouds {
    /// # Safety
    /// The context must stay current through destruction.
    pub unsafe fn new(api: crate::GlTextureApi) -> Result<Self, String> {
        let mut texture = 0;
        unsafe { (api.gen_textures)(1, &mut texture) };
        if texture == 0 {
            return Err("Could not allocate reflection cloud lookup".into());
        }
        let result = Self { api, texture };
        unsafe {
            result.bind();
            (api.active_texture)(0x84c0 + REFLECTION_CLOUD_UNIT);
            (api.tex_image_2d)(
                0x0de1,
                0,
                0x8058,
                REFLECTION_CLOUD_WIDTH as i32,
                REFLECTION_CLOUD_HEIGHT as i32,
                0,
                0x1908,
                0x1401,
                reflection_cloud_pixels().as_ptr().cast(),
            );
            for (parameter, value) in [
                (0x2801, 0x2601),
                (0x2800, 0x2601),
                (0x2802, 0x2901),
                (0x2803, 0x812f),
            ] {
                (api.tex_parameter_i)(0x0de1, parameter, value);
            }
            let error = (api.get_error)();
            (api.active_texture)(0x84c0);
            if error != 0 {
                return Err(format!("Reflection cloud upload error 0x{error:04x}"));
            }
        }
        Ok(result)
    }
    /// # Safety
    /// The texture's OpenGL context must be current.
    pub unsafe fn bind(&self) {
        unsafe {
            (self.api.active_texture)(0x84c0 + REFLECTION_CLOUD_UNIT);
            (self.api.bind_texture)(0x0de1, self.texture);
            (self.api.active_texture)(0x84c0);
        }
    }
}
impl Drop for GlReflectionClouds {
    fn drop(&mut self) {
        unsafe { (self.api.delete_textures)(1, &self.texture) };
    }
}

/// RGBA8 linear data, with the north pole in the first row. Sample using
/// longitude atan(z, x) and latitude acos(y). Coverage is applied in shading.
pub fn reflection_cloud_pixels() -> &'static [u8] {
    include_bytes!("../assets/reflection-clouds.rgba")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookup_is_static_and_contains_directional_detail() {
        let pixels = reflection_cloud_pixels();
        assert_eq!(
            pixels.len(),
            (REFLECTION_CLOUD_WIDTH * REFLECTION_CLOUD_HEIGHT * 4) as usize
        );
        assert_eq!(pixels.as_ptr(), reflection_cloud_pixels().as_ptr());
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] > 120));
        assert!(pixels[pixels.len() / 2..]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] == 0));
    }
}
