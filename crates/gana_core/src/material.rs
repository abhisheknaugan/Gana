/// Linear base color and metallic-roughness factors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub base_color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [0.65, 0.65, 0.65, 1.],
            roughness: 0.7,
            metallic: 0.,
        }
    }
}
impl Material {
    /// Defaults defined by glTF's metallic-roughness model.
    pub fn gltf_default() -> Self {
        Self {
            base_color: [1.; 4],
            roughness: 1.,
            metallic: 1.,
        }
    }
    pub fn factors(self) -> [f32; 6] {
        [
            self.base_color[0],
            self.base_color[1],
            self.base_color[2],
            self.base_color[3],
            self.roughness,
            self.metallic,
        ]
    }
    pub fn from_factors(f: [f32; 6]) -> Result<Self, String> {
        let value = Self {
            base_color: [f[0], f[1], f[2], f[3]],
            roughness: f[4],
            metallic: f[5],
        };
        value.validate()?;
        Ok(value)
    }
    pub fn validate(self) -> Result<(), String> {
        if self
            .factors()
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
        {
            Ok(())
        } else {
            Err("Material factors must be between 0 and 1".into())
        }
    }
}
/// A tangent-space normal map using the mesh's first UV set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalTexture {
    pub texture: u32,
    pub scale: f32,
}
