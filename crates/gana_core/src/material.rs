/// Linear base color and metallic-roughness factors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub base_color: [f32; 4],
    pub roughness: f32,
    pub metallic: f32,
    /// Linear RGB light emitted by the surface. This does not illuminate other objects.
    pub emissive: [f32; 3],
}

impl Default for Material {
    fn default() -> Self {
        Self {
            base_color: [0.65, 0.65, 0.65, 1.],
            roughness: 0.7,
            metallic: 0.,
            emissive: [0.; 3],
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
            emissive: [0.; 3],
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
            emissive: [0.; 3],
        };
        value.validate()?;
        Ok(value)
    }
    /// All factors, including emission, for render and cache keys.
    pub fn all_factors(self) -> [f32; 9] {
        let [r, g, b, a, roughness, metallic] = self.factors();
        let [er, eg, eb] = self.emissive;
        [r, g, b, a, roughness, metallic, er, eg, eb]
    }
    pub fn from_all_factors(f: [f32; 9]) -> Result<Self, String> {
        let mut value = Self::from_factors(f[..6].try_into().map_err(|_| "Invalid material")?)?;
        value.emissive = [f[6], f[7], f[8]];
        value.validate()?;
        Ok(value)
    }
    pub fn validate(self) -> Result<(), String> {
        if self
            .all_factors()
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

/// glTF occlusion uses the red channel and blends with unoccluded lighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OcclusionTexture {
    pub texture: u32,
    pub strength: f32,
}

/// Additional per-material texture bindings using the first UV set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceTextures {
    pub emissive: Option<u32>,
    pub occlusion: Option<OcclusionTexture>,
}
