//! Reusable, camera-dependent particle draw preparation.
use crate::math::{Frustum, V3};
use gana_core::Affine;
use gana_runtime::{ParticleBatch, ParticleInstance};

/// White radial alpha sprite for soft camera-facing particles.
pub fn soft_sprite_pixels() -> Vec<u8> {
    const SIZE: usize = 64;
    let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = (x as f32 + 0.5) * (2. / SIZE as f32) - 1.;
            let dy = (y as f32 + 0.5) * (2. / SIZE as f32) - 1.;
            let t = (1. - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
            let alpha = t * t * (3. - 2. * t);
            pixels.extend_from_slice(&[255, 255, 255, (alpha * 255.).round() as u8]);
        }
    }
    pixels
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParticleViewStats {
    pub visible_batches: usize,
    pub culled_batches: usize,
    pub visible_instances: usize,
}

#[derive(Default)]
pub struct ParticleView {
    instances: Vec<ParticleInstance>,
    stats: ParticleViewStats,
}

impl ParticleView {
    pub fn clear(&mut self) {
        self.instances.clear();
        self.stats = ParticleViewStats::default();
    }

    pub fn prepare(
        &mut self,
        instances: &[ParticleInstance],
        batches: &[ParticleBatch],
        frustum: &Frustum,
        eye: V3,
        forward: V3,
    ) {
        self.clear();
        for batch in batches {
            let Some(items) = instances.get(batch.range.clone()) else {
                continue;
            };
            if frustum.intersects(batch.bounds, Affine::default()) {
                self.stats.visible_batches += 1;
                self.instances.extend_from_slice(items);
            } else {
                self.stats.culled_batches += 1;
            }
        }
        let depth = |p: &ParticleInstance| (V3::from(p.position) - eye).dot(forward);
        self.instances.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        self.stats.visible_instances = self.instances.len();
    }

    pub fn instances(&self) -> &[ParticleInstance] {
        &self.instances
    }

    pub fn stats(&self) -> ParticleViewStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Camera;

    #[test]
    fn soft_sprite_has_transparent_edges_and_symmetric_alpha() {
        let pixels = soft_sprite_pixels();
        let alpha = |x: usize, y: usize| pixels[(y * 64 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert!(alpha(31, 31) > 240);
        assert_eq!(alpha(15, 20), alpha(48, 43));
        assert!(alpha(15, 20) < alpha(31, 31));
    }

    #[test]
    fn culls_batches_and_sorts_visible_instances_across_emitters() {
        let camera = Camera {
            position: V3::default(),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            vertical_fov: 45.,
        };
        let frustum = Frustum::new(camera, 1.);
        let instances: Vec<_> = [[0., 0., 2.], [100., 0., 1.], [0., 0., 4.]]
            .into_iter()
            .map(|position| ParticleInstance {
                sprite: gana_core::ParticleSprite::Square,
                sprite_texture_id: None,
                position,
                size: 0.1,
                color: [1.; 4],
            })
            .collect();
        let batches: Vec<_> = instances
            .iter()
            .enumerate()
            .map(|(i, p)| ParticleBatch {
                object: i as u64 + 1,
                bounds: [p.position.map(|v| v - 0.1), p.position.map(|v| v + 0.1)],
                range: i..i + 1,
            })
            .collect();
        let mut view = ParticleView::default();
        view.prepare(
            &instances,
            &batches,
            &frustum,
            camera.position,
            camera.forward(),
        );
        assert_eq!(
            view.stats(),
            ParticleViewStats {
                visible_batches: 2,
                culled_batches: 1,
                visible_instances: 2
            }
        );
        assert_eq!(view.instances(), &[instances[2], instances[0]]);
        view.prepare(&[], &batches, &frustum, camera.position, camera.forward());
        assert_eq!(view.stats(), ParticleViewStats::default());
    }
}
