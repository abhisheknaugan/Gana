use gana_core::{Material, Mesh, NormalTexture, SurfaceTextures};

/// Backend-independent material and texture references for one mesh slot.
#[derive(Clone, Copy, Debug)]
pub struct RenderSurface {
    pub material: Material,
    pub base: Option<u32>,
    pub normal: Option<NormalTexture>,
    pub metallic_roughness: Option<u32>,
    pub extra: SurfaceTextures,
}

impl RenderSurface {
    /// The directional depth shader samples only the base color alpha.
    pub(crate) fn depth_textures(self) -> Self {
        Self {
            normal: None,
            metallic_roughness: None,
            extra: SurfaceTextures::default(),
            ..self
        }
    }
}

/// Object overrides replace factors while retaining the source slot's textures.
pub fn resolve_render_surface(
    mesh: &Mesh,
    slot: Option<u32>,
    material_override: Option<Material>,
) -> RenderSurface {
    let slot = slot.map(|i| i as usize);
    RenderSurface {
        material: material_override
            .or_else(|| slot.and_then(|i| mesh.materials().get(i).copied()))
            .unwrap_or_default(),
        base: slot.and_then(|i| mesh.material_textures().get(i).copied().flatten()),
        normal: slot.and_then(|i| mesh.normal_textures().get(i).copied().flatten()),
        metallic_roughness: slot
            .and_then(|i| mesh.metallic_roughness_textures().get(i).copied().flatten()),
        extra: slot
            .and_then(|i| mesh.surface_textures().get(i).copied())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{OcclusionTexture, Texture};

    #[test]
    fn overrides_preserve_source_texture_bindings() {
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
                scale: 0.5,
            })])
            .unwrap()
            .with_metallic_roughness_textures(vec![Some(0)])
            .unwrap()
            .with_surface_textures(vec![SurfaceTextures {
                emissive: Some(0),
                occlusion: Some(OcclusionTexture {
                    texture: 0,
                    strength: 0.4,
                }),
            }])
            .unwrap();
        let override_material = Material {
            metallic: 1.,
            ..Default::default()
        };
        let surface = resolve_render_surface(&mesh, Some(0), Some(override_material));
        assert_eq!(surface.material, override_material);
        assert_eq!(surface.base, Some(0));
        assert_eq!(surface.normal.unwrap().scale, 0.5);
        assert_eq!(surface.metallic_roughness, Some(0));
        assert_eq!(surface.extra.emissive, Some(0));
        assert_eq!(surface.extra.occlusion.unwrap().strength, 0.4);
        let depth = surface.depth_textures();
        assert_eq!(depth.base, surface.base);
        assert_eq!(depth.material, surface.material);
        assert!(depth.normal.is_none());
        assert!(depth.metallic_roughness.is_none());
        assert_eq!(depth.extra, SurfaceTextures::default());
        let missing = resolve_render_surface(&mesh, None, None);
        assert!(missing.base.is_none());
        assert_eq!(missing.material, Material::default());
    }
}
