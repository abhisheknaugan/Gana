//! Texture references used by a runtime material.
use crate::RenderSurface;
use gana_core::{Mesh, Texture, TextureUsage};

/// The same image can need distinct GPU storage for different sampling uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurfaceTextureKey {
    pub content: u64,
    pub usage: TextureUsage,
}

/// Texture units in shader order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceTextureSet {
    pub base: Option<SurfaceTextureKey>,
    pub normal: Option<SurfaceTextureKey>,
    pub metallic_roughness: Option<SurfaceTextureKey>,
    pub emissive: Option<SurfaceTextureKey>,
    pub occlusion: Option<SurfaceTextureKey>,
}

impl SurfaceTextureSet {
    pub fn resolve(mesh: &Mesh, surface: RenderSurface) -> Result<Self, String> {
        let key = |index: Option<u32>, usage| -> Result<Option<SurfaceTextureKey>, String> {
            index
                .map(|i| {
                    let texture = mesh
                        .textures()
                        .get(i as usize)
                        .ok_or("Missing surface texture")?;
                    Ok(SurfaceTextureKey {
                        content: texture.content_id(),
                        usage,
                    })
                })
                .transpose()
        };
        Ok(Self {
            base: key(surface.base, TextureUsage::Color)?,
            normal: key(surface.normal.map(|n| n.texture), TextureUsage::Normal)?,
            metallic_roughness: key(surface.metallic_roughness, TextureUsage::Data)?,
            emissive: key(surface.extra.emissive, TextureUsage::Color)?,
            occlusion: key(
                surface.extra.occlusion.map(|o| o.texture),
                TextureUsage::Data,
            )?,
        })
    }

    pub fn units(self) -> [Option<SurfaceTextureKey>; 5] {
        [
            self.base,
            self.normal,
            self.metallic_roughness,
            self.emissive,
            self.occlusion,
        ]
    }

    /// Resolve the actual source images without assuming content IDs are unique.
    pub fn images(
        mesh: &Mesh,
        surface: RenderSurface,
    ) -> Result<Vec<(SurfaceTextureKey, &Texture)>, String> {
        let keys = Self::resolve(mesh, surface)?.units();
        let indices = [
            surface.base,
            surface.normal.map(|n| n.texture),
            surface.metallic_roughness,
            surface.extra.emissive,
            surface.extra.occlusion.map(|o| o.texture),
        ];
        Ok(keys
            .into_iter()
            .zip(indices)
            .filter_map(|(key, index)| {
                key.zip(index)
                    .map(|(key, index)| (key, &mesh.textures()[index as usize]))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Material, NormalTexture, OcclusionTexture, SurfaceTextures};

    #[test]
    fn same_image_has_usage_specific_keys() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_normal_textures(vec![Some(NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap()
            .with_metallic_roughness_textures(vec![Some(0)])
            .unwrap()
            .with_surface_textures(vec![SurfaceTextures {
                emissive: Some(0),
                occlusion: Some(OcclusionTexture {
                    texture: 0,
                    strength: 1.,
                }),
            }])
            .unwrap();
        let surface = crate::resolve_render_surface(&mesh, Some(0), None);
        let keys = SurfaceTextureSet::resolve(&mesh, surface).unwrap();
        assert_eq!(keys.base, keys.emissive);
        assert_eq!(keys.metallic_roughness, keys.occlusion);
        assert_ne!(keys.base, keys.normal);
        assert_ne!(keys.normal, keys.metallic_roughness);
        assert_eq!(SurfaceTextureSet::images(&mesh, surface).unwrap().len(), 5);
        let invalid = RenderSurface {
            base: Some(9),
            ..surface
        };
        assert!(SurfaceTextureSet::resolve(&mesh, invalid).is_err());
    }
}
