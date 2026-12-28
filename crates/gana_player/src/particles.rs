//! Camera-facing presentation of runtime particle instances.
use gana_core::{ParticleSprite, Scene, Texture, TextureUsage};
use gana_runtime::{GlTextureDevice, ParticleInstance, RenderCamera, SurfaceTextureKey};
use gana_win32::*;
use std::collections::{HashMap, HashSet};

pub struct ParticleSprites {
    soft: Texture,
    instances: Vec<ParticleInstance>,
}
impl ParticleSprites {
    pub fn new() -> Result<Self, String> {
        let mut pixels = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64 {
            for x in 0..64 {
                let dx = (x as f32 + 0.5) / 32. - 1.;
                let dy = (y as f32 + 0.5) / 32. - 1.;
                let t = (1. - dx.hypot(dy)).clamp(0., 1.);
                let alpha = (t * t * (3. - 2. * t) * 255.).round() as u8;
                pixels.extend_from_slice(&[255, 255, 255, alpha]);
            }
        }
        Ok(Self {
            soft: Texture::new(64, 64, pixels)?,
            instances: Vec::new(),
        })
    }

    pub unsafe fn render(
        &mut self,
        particles: &gana_runtime::SceneParticles,
        scene: &Scene,
        camera: RenderCamera,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        particles.instances(&mut self.instances);
        if self.instances.is_empty() {
            return Ok(());
        }
        let needed: HashSet<_> = self
            .instances
            .iter()
            .filter_map(|p| p.sprite_texture_id)
            .collect();
        let mut sources = HashMap::new();
        if !needed.is_empty() {
            for image in scene
                .particle_emitters
                .iter()
                .filter_map(|e| e.settings.sprite_texture.as_ref())
            {
                let id = image.content_id();
                if needed.contains(&id) && sources.insert(id, image).is_some_and(|old| old != image)
                {
                    return Err("Particle sprite content ID collision".into());
                }
            }
        }
        if needed.iter().any(|id| !sources.contains_key(id)) {
            return Err("Missing particle sprite".into());
        }
        if self
            .instances
            .iter()
            .any(|p| p.sprite_texture_id.is_none() && p.sprite == ParticleSprite::Soft)
            && sources
                .insert(self.soft.content_id(), &self.soft)
                .is_some_and(|old| old != &self.soft)
        {
            return Err("Particle sprite content ID collision".into());
        }
        let key = |content| SurfaceTextureKey {
            content,
            usage: TextureUsage::Color,
        };
        let pins =
            if sources.is_empty() {
                None
            } else {
                Some(textures.prepare_scoped_textures(
                    sources.iter().map(|(&id, &image)| (key(id), image)),
                )?)
            };
        let result = (|| {
            let images: HashMap<_, _> = sources
                .keys()
                .map(|&id| {
                    Ok((
                        id,
                        textures.name(key(id)).ok_or("Missing particle texture")?,
                    ))
                })
                .collect::<Result<_, String>>()?;
            unsafe {
                crate::gl::use_fixed_pipeline()?;
            }
            let view = camera.view_matrix();
            let right = [view[0], view[4], view[8]];
            let up = [view[1], view[5], view[9]];
            unsafe {
                glMatrixMode(0x1701);
                glLoadIdentity();
                glMultMatrixf(camera.view_projection().as_ptr());
                glMatrixMode(0x1700);
                glLoadIdentity();
                glEnable(0x0b71);
                glEnable(0x0be2);
                glBlendFunc(0x0302, 0x0303);
                glDepthMask(0);
            }
            let mut bound: Option<Option<u32>> = None;
            for p in &self.instances {
                let image = p
                    .sprite_texture_id
                    .or_else(|| {
                        (p.sprite == ParticleSprite::Soft).then_some(self.soft.content_id())
                    })
                    .and_then(|id| images.get(&id).copied());
                if bound != Some(image) {
                    unsafe {
                        if bound.is_some() {
                            glEnd();
                        }
                        if let Some(name) = image {
                            glEnable(0x0de1);
                            glBindTexture(0x0de1, name);
                        } else {
                            glDisable(0x0de1);
                        }
                        glBegin(7);
                    }
                    bound = Some(image);
                }
                unsafe {
                    glColor4f(p.color[0], p.color[1], p.color[2], p.color[3]);
                    for (u, v) in [(0., 0.), (1., 0.), (1., 1.), (0., 1.)] {
                        let x = (u - 0.5) * p.size;
                        let y = (v - 0.5) * p.size;
                        let point: [f32; 3] =
                            std::array::from_fn(|i| p.position[i] + right[i] * x + up[i] * y);
                        glTexCoord2f(u, 1. - v);
                        glVertex3f(point[0], point[1], point[2]);
                    }
                }
            }
            unsafe {
                if bound.is_some() {
                    glEnd();
                }
                glDisable(0x0de1);
                glBindTexture(0x0de1, 0);
                glDepthMask(1);
                glDisable(0x0be2);
            }
            Ok(())
        })();
        if let Some(pins) = pins {
            textures.release_texture_pins(pins);
        }
        result
    }
}
