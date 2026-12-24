//! Connect material texture bindings to budgeted mip residency.
use crate::{
    MipUpload, RenderSurface, SurfaceTextureKey, SurfaceTextureSet, TextureMip, TextureMipStream,
};
use gana_core::Mesh;
use std::collections::BTreeMap;

/// Tracks usage-specific material images. The caller owns GPU uploads and eviction.
pub struct SurfaceMipStream {
    stream: TextureMipStream,
    ids: BTreeMap<SurfaceTextureKey, u64>,
    next: u64,
}

impl SurfaceMipStream {
    pub fn new(budget: usize) -> Self {
        Self {
            stream: TextureMipStream::new(budget),
            ids: BTreeMap::new(),
            next: 1,
        }
    }

    /// Register all images used by a surface, rolling back if roots cannot fit.
    pub fn register(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
    ) -> Result<Vec<MipUpload>, String> {
        let images = SurfaceTextureSet::images(mesh, surface)?;
        let missing: std::collections::BTreeSet<_> = images
            .iter()
            .map(|(key, _)| *key)
            .filter(|key| !self.ids.contains_key(key))
            .collect();
        if !self.stream.can_register(missing.len())
            || self.next.checked_add(missing.len() as u64).is_none()
        {
            return Err("Insufficient pinned texture budget or ID space".into());
        }
        let mut added = Vec::new();
        let mut uploads = Vec::new();
        for (key, image) in images {
            if self.ids.contains_key(&key) {
                continue;
            }
            let id = self.next;
            self.next = self
                .next
                .checked_add(1)
                .ok_or("Texture ID space exhausted")?;
            match self.stream.register(id, image.clone(), key.usage) {
                Ok(upload) => {
                    self.ids.insert(key, id);
                    added.push(key);
                    uploads.push(upload);
                }
                Err(error) => {
                    for key in added {
                        let id = self.ids.remove(&key).unwrap();
                        self.stream.unregister(id);
                    }
                    return Err(error);
                }
            }
        }
        Ok(uploads)
    }

    pub fn begin_frame(&mut self) {
        self.stream.begin_frame();
    }

    /// Compute a requested level for each shader texture unit.
    pub fn projected_levels(
        mesh: &Mesh,
        surface: RenderSurface,
        pixels: [f32; 2],
    ) -> Result<[u8; 5], String> {
        if pixels.iter().any(|v| !v.is_finite() || *v <= 0.) {
            return Err("Invalid projected texture size".into());
        }
        let keys = SurfaceTextureSet::resolve(mesh, surface)?.units();
        let images: BTreeMap<_, _> = SurfaceTextureSet::images(mesh, surface)?
            .into_iter()
            .collect();
        let mut levels = [0; 5];
        for (level, key) in levels.iter_mut().zip(keys) {
            if let Some(key) = key {
                let image = images[&key];
                let ratio =
                    (image.width() as f32 / pixels[0]).max(image.height() as f32 / pixels[1]);
                *level = (ratio.log2().floor().max(0.) as u8)
                    .min(image.width().max(image.height()).ilog2() as u8);
            }
        }
        Ok(levels)
    }

    /// Request mips from the projected pixel size of a full UV tile.
    pub fn request(
        &mut self,
        mesh: &Mesh,
        surface: RenderSurface,
        pixels: [f32; 2],
        priority: f32,
    ) -> Result<(), String> {
        if !priority.is_finite() || priority < 0. {
            return Err("Invalid projected texture size or priority".into());
        }
        let levels = Self::projected_levels(mesh, surface, pixels)?;
        let keys = SurfaceTextureSet::resolve(mesh, surface)?.units();
        let mut requests = Vec::new();
        for (key, level) in keys.into_iter().zip(levels) {
            let Some(key) = key else { continue };
            let id = *self
                .ids
                .get(&key)
                .ok_or("Surface texture is not registered")?;
            requests.push(TextureMip { texture: id, level });
        }
        for key in requests {
            self.stream.request_best_fit(key, priority);
        }
        Ok(())
    }

    pub fn update(&mut self, max_uploads: usize) -> Vec<MipUpload> {
        self.stream.update(max_uploads)
    }

    pub fn update_budgeted(&mut self, max_uploads: usize, max_bytes: usize) -> Vec<MipUpload> {
        self.stream.update_budgeted(max_uploads, max_bytes)
    }

    pub fn resolve(
        &self,
        key: SurfaceTextureKey,
        level: u8,
    ) -> Option<(TextureMip, &gana_core::Texture)> {
        self.stream.resolve(TextureMip {
            texture: *self.ids.get(&key)?,
            level,
        })
    }

    pub fn resident_bytes(&self) -> usize {
        self.stream.resident_bytes()
    }

    pub fn registered_keys(&self) -> impl Iterator<Item = SurfaceTextureKey> + '_ {
        self.ids.keys().copied()
    }

    pub fn set_budget(&mut self, budget: usize) -> Result<Vec<TextureMip>, String> {
        self.stream.set_budget(budget)
    }

    /// Release a texture after its last material reference is removed.
    pub fn unregister(&mut self, key: SurfaceTextureKey) -> Vec<TextureMip> {
        self.ids
            .remove(&key)
            .map_or_else(Vec::new, |id| self.stream.unregister(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve_render_surface;
    use gana_core::{Material, NormalTexture, Texture};

    #[test]
    fn material_requests_share_usage_keys_and_roll_back_failed_registration() {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
            .unwrap()
            .with_materials(vec![Material::default()], vec![0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 3],
                vec![Texture::new(3, 3, [128, 128, 255, 255].repeat(9)).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_normal_textures(vec![Some(NormalTexture {
                texture: 0,
                scale: 1.,
            })])
            .unwrap();
        let surface = resolve_render_surface(&mesh, Some(0), None);
        let mut small = SurfaceMipStream::new(4);
        assert!(small.register(&mesh, surface).is_err());
        assert_eq!(small.resident_bytes(), 0);
        let mut stream = SurfaceMipStream::new(100);
        assert_eq!(stream.register(&mesh, surface).unwrap().len(), 2);
        assert!(stream.register(&mesh, surface).unwrap().is_empty());
        stream.begin_frame();
        assert!(stream.request(&mesh, surface, [f32::NAN, 1.], 1.).is_err());
        stream.request(&mesh, surface, [3., 3.], 1.).unwrap();
        assert_eq!(stream.update(2).len(), 2);
        let key = SurfaceTextureSet::resolve(&mesh, surface)
            .unwrap()
            .normal
            .unwrap();
        assert_eq!(stream.resolve(key, 0).unwrap().1.width(), 3);
        assert_eq!(stream.unregister(key).len(), 2);
    }
}
