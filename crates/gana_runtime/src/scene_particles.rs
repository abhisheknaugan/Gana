//! Runtime playback of object-attached scene particle emitters.
use crate::{ParticleEmitter, ParticleInstance, ParticleStep};
use gana_core::Scene;
use std::collections::HashMap;

struct Effect {
    object: u64,
    config: gana_core::SceneParticleEmitter,
    position: [f32; 3],
    velocity: [f32; 3],
    emitter: ParticleEmitter,
}

/// A contiguous range of extracted instances and its conservative world bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleBatch {
    pub object: u64,
    pub bounds: [[f32; 3]; 2],
    pub range: std::ops::Range<usize>,
}

/// A snapshot of scene emitter settings. Transform changes are sampled on advance.
pub struct SceneParticles {
    effects: Vec<Effect>,
}

impl SceneParticles {
    /// Preserve live particles for unchanged resident emitters. Evicted effects are
    /// discarded, and newly resident effects begin with their authored start state.
    pub fn sync_resident(&mut self, scene: &Scene) -> Result<(), String> {
        scene.validate_particles()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(scene.world_transforms()?)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        let existing: HashMap<_, _> = self.effects.iter().map(|e| (e.object, &e.config)).collect();
        let mut additions = HashMap::new();
        for config in &scene.particle_emitters {
            let position = positions[&config.object];
            if !valid_position(position) {
                return Err("Invalid particle emitter world position".into());
            }
            if existing
                .get(&config.object)
                .is_some_and(|old| **old == *config)
            {
                continue;
            }
            let mut emitter = ParticleEmitter::new(config.settings.clone(), config.seed)?;
            if !config.autostart {
                emitter.stop();
            }
            additions.insert(
                config.object,
                Effect {
                    object: config.object,
                    config: config.clone(),
                    position,
                    velocity: [0.; 3],
                    emitter,
                },
            );
        }
        let mut old: HashMap<_, _> = self.effects.drain(..).map(|e| (e.object, e)).collect();
        for config in &scene.particle_emitters {
            let effect = additions
                .remove(&config.object)
                .or_else(|| old.remove(&config.object))
                .ok_or("Missing resident particle emitter")?;
            self.effects.push(effect);
        }
        Ok(())
    }

    pub(crate) fn validate_origin_shift(&self, delta: [f32; 3]) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid particle origin shift".into());
        }
        for effect in &self.effects {
            crate::spatial_origin::shifted_bounded_position(effect.position, delta)?;
            effect.emitter.validate_origin_shift(delta)?;
        }
        Ok(())
    }

    /// Shift live particles and emitter history together. Shift the scene separately
    /// before the next advance. Velocities and emission clocks are unchanged.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        self.validate_origin_shift(delta)?;
        for effect in &mut self.effects {
            effect.position = std::array::from_fn(|i| effect.position[i] - delta[i]);
            effect.emitter.shift_origin(delta)?;
        }
        Ok(())
    }

    pub fn new(scene: &Scene) -> Result<Self, String> {
        Self::build(scene, None)
    }

    /// Snapshot one emitter with a temporary autostart override, without cloning scene assets.
    pub fn for_object(scene: &Scene, object: u64, autostart: bool) -> Result<Self, String> {
        if !scene.particle_emitters.iter().any(|e| e.object == object) {
            return Err("Unknown particle emitter".into());
        }
        Self::build(scene, Some((object, autostart)))
    }

    fn build(scene: &Scene, selected: Option<(u64, bool)>) -> Result<Self, String> {
        scene.validate_particles()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(scene.world_transforms()?)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        let mut effects = Vec::with_capacity(if selected.is_some() {
            1
        } else {
            scene.particle_emitters.len()
        });
        for config in &scene.particle_emitters {
            if selected.is_some_and(|(id, _)| id != config.object) {
                continue;
            }
            let position = positions[&config.object];
            if !valid_position(position) {
                return Err("Invalid particle emitter world position".into());
            }
            let mut emitter = ParticleEmitter::new(config.settings.clone(), config.seed)?;
            if !selected.map_or(config.autostart, |(_, autostart)| autostart) {
                emitter.stop();
            }
            effects.push(Effect {
                object: config.object,
                config: config.clone(),
                position,
                velocity: [0.; 3],
                emitter,
            });
        }
        Ok(Self { effects })
    }

    /// Update transforms and advance each effect. Settings changes require a new snapshot.
    /// Returned step counters are summed across emitters.
    pub fn advance(&mut self, scene: &Scene, elapsed: f64) -> Result<ParticleStep, String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid particle step".into());
        }
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(scene.world_transforms()?)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        for effect in &self.effects {
            if !positions
                .get(&effect.object)
                .is_some_and(|p| valid_position(*p))
            {
                return Err("Missing or invalid particle emitter object".into());
            }
        }
        let mut total = ParticleStep::default();
        for effect in &mut self.effects {
            let position = positions[&effect.object];
            let velocity = if elapsed > 0. && elapsed <= 0.25 {
                std::array::from_fn(|i| {
                    ((f64::from(position[i]) - f64::from(effect.position[i])) / elapsed) as f32
                })
            } else {
                [0.; 3]
            };
            let speed = velocity[0].hypot(velocity[1]).hypot(velocity[2]);
            let continuous = elapsed > 0. && elapsed <= 0.25 && speed.is_finite() && speed <= 1000.;
            effect.velocity = if continuous { velocity } else { [0.; 3] };
            // Teleports and long gaps should not draw an artificial emission trail.
            let start = if continuous {
                effect.position
            } else {
                position
            };
            let step = effect
                .emitter
                .advance_swept(elapsed, start, position, effect.velocity)?;
            effect.position = position;
            total.steps += step.steps;
            total.spawned += step.spawned;
            total.dropped_seconds += step.dropped_seconds;
        }
        Ok(total)
    }

    pub fn set_emitting(&mut self, object: u64, emitting: bool) -> Result<(), String> {
        let effect = self
            .effects
            .iter_mut()
            .find(|e| e.object == object)
            .ok_or("Unknown particle emitter")?;
        if emitting {
            effect.emitter.resume();
        } else {
            effect.emitter.stop();
        }
        Ok(())
    }

    pub fn restart(&mut self, object: u64) -> Result<(), String> {
        self.effects
            .iter_mut()
            .find(|e| e.object == object)
            .ok_or("Unknown particle emitter")?
            .emitter
            .restart();
        Ok(())
    }

    pub fn burst(&mut self, object: u64, count: usize) -> Result<usize, String> {
        let effect = self
            .effects
            .iter_mut()
            .find(|e| e.object == object)
            .ok_or("Unknown particle emitter")?;
        effect
            .emitter
            .burst_with_velocity(count, effect.position, effect.velocity)
    }

    /// Extract instances and per-emitter bounds in matching ranges. Empty emitters are omitted.
    /// Both output buffers are replaced and can be reused across frames.
    pub fn instances_with_bounds(
        &self,
        output: &mut Vec<ParticleInstance>,
        batches: &mut Vec<ParticleBatch>,
    ) {
        output.clear();
        batches.clear();
        for effect in &self.effects {
            if let Some(bounds) = effect.emitter.bounds() {
                let start = output.len();
                effect.emitter.append_instances(output);
                batches.push(ParticleBatch {
                    object: effect.object,
                    bounds,
                    range: start..output.len(),
                });
            }
        }
    }

    /// Extract all instances for a renderer. The caller owns the output buffer.
    pub fn instances(&self, output: &mut Vec<ParticleInstance>) {
        output.clear();
        for effect in &self.effects {
            effect.emitter.append_instances(output);
        }
    }
}

fn valid_position(position: [f32; 3]) -> bool {
    position.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{ParticleSettings, SceneObject, SceneParticleEmitter};

    fn scene() -> Scene {
        Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Effect".into(),
                transform: Default::default(),
            }],
            particle_emitters: vec![SceneParticleEmitter {
                object: 1,
                seed: 42,
                autostart: false,
                settings: ParticleSettings {
                    rate: 120.,
                    gravity: [0.; 3],
                    ..Default::default()
                },
            }],
            ..Default::default()
        }
    }

    #[test]
    fn streamed_effects_keep_live_particles_until_eviction() {
        let mut scene = scene();
        scene.particle_emitters[0].autostart = true;
        let mut reference = SceneParticles::new(&scene).unwrap();
        let mut streamed = SceneParticles::new(&scene).unwrap();
        reference.advance(&scene, 0.05).unwrap();
        streamed.advance(&scene, 0.05).unwrap();
        streamed.sync_resident(&scene).unwrap();
        reference.advance(&scene, 0.05).unwrap();
        streamed.advance(&scene, 0.05).unwrap();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        reference.instances(&mut a);
        streamed.instances(&mut b);
        assert!(!a.is_empty());
        assert_eq!(a, b);
        let mut invalid = scene.clone();
        invalid.objects.clear();
        assert!(streamed.sync_resident(&invalid).is_err());
        streamed.instances(&mut b);
        assert_eq!(a, b);
        streamed.sync_resident(&Scene::default()).unwrap();
        streamed.instances(&mut b);
        assert!(b.is_empty());
        streamed.sync_resident(&scene).unwrap();
        let mut fresh = SceneParticles::new(&scene).unwrap();
        fresh.advance(&scene, 0.05).unwrap();
        streamed.advance(&scene, 0.05).unwrap();
        fresh.instances(&mut a);
        streamed.instances(&mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn particle_rebase_preserves_live_motion_and_emitter_history() {
        let mut scene = scene();
        scene.objects[0].transform.position = [5000., 0., 0.];
        scene.particle_emitters[0].autostart = true;
        scene.particle_emitters[0].settings.speed = [0., 0.];
        let mut reference = SceneParticles::new(&scene).unwrap();
        let mut shifted = SceneParticles::new(&scene).unwrap();
        reference.advance(&scene, 1. / 60.).unwrap();
        shifted.advance(&scene, 1. / 60.).unwrap();
        assert!(shifted.shift_origin([f32::NAN, 0., 0.]).is_err());
        shifted.shift_origin([5120., 0., 0.]).unwrap();
        scene.objects[0].transform.position[0] += 1.;
        reference.advance(&scene, 1. / 60.).unwrap();
        scene.objects[0].transform.position[0] -= 5120.;
        shifted.advance(&scene, 1. / 60.).unwrap();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        reference.instances(&mut a);
        shifted.instances(&mut b);
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert!((a.position[0] - 5120. - b.position[0]).abs() < 0.002);
            assert_eq!(a.position[1..], b.position[1..]);
            assert_eq!(a.color, b.color);
        }
        assert_eq!(reference.effects[0].velocity, shifted.effects[0].velocity);
    }

    #[test]
    fn single_emitter_snapshot_overrides_autostart_without_editing_scene() {
        let scene = scene();
        let original = scene.clone();
        let mut preview = SceneParticles::for_object(&scene, 1, true).unwrap();
        assert!(preview.advance(&scene, 0.1).unwrap().spawned > 0);
        assert!(SceneParticles::for_object(&scene, 99, true).is_err());
        assert_eq!(scene, original);
    }

    #[test]
    fn extracted_batches_match_instances_and_omit_empty_emitters() {
        let mut scene = scene();
        let mut other = scene.objects[0].clone();
        other.id = 2;
        other.transform.position = [100., 0., 0.];
        scene.objects.push(other);
        let mut config = scene.particle_emitters[0].clone();
        config.object = 2;
        scene.particle_emitters.push(config);
        let mut particles = SceneParticles::new(&scene).unwrap();
        particles.burst(1, 2).unwrap();
        let (mut instances, mut batches) = (Vec::new(), Vec::new());
        particles.instances_with_bounds(&mut instances, &mut batches);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].object, 1);
        assert_eq!(batches[0].range, 0..2);
        particles.burst(2, 1).unwrap();
        particles.instances_with_bounds(&mut instances, &mut batches);
        assert_eq!(batches[1].range, 2..3);
        assert!(batches[1].bounds[0][0] > 99.);
        for batch in &batches {
            for instance in &instances[batch.range.clone()] {
                for axis in 0..3 {
                    assert!(instance.position[axis] >= batch.bounds[0][axis]);
                    assert!(instance.position[axis] <= batch.bounds[1][axis]);
                }
            }
        }
    }

    #[test]
    fn moving_emitter_samples_each_particle_tick_during_catchup() {
        let mut scene = scene();
        let config = &mut scene.particle_emitters[0];
        config.autostart = true;
        config.settings.speed = [0., 0.];
        config.settings.lifetime = [2., 2.];
        config.settings.rate = 120.;
        let mut one_frame = SceneParticles::new(&scene).unwrap();
        let mut split = SceneParticles::new(&scene).unwrap();
        scene.objects[0].transform.position = [2., 0., 0.];
        one_frame.advance(&scene, 2. / 120.).unwrap();
        scene.objects[0].transform.position = [1., 0., 0.];
        split.advance(&scene, 1. / 120.).unwrap();
        scene.objects[0].transform.position = [2., 0., 0.];
        split.advance(&scene, 1. / 120.).unwrap();
        let (mut a, mut b) = (Vec::new(), Vec::new());
        one_frame.instances(&mut a);
        split.instances(&mut b);
        assert_eq!(a, b);
        assert_eq!(a.len(), 2);
        // The first particle starts at x=1 and inherits 120 units/s for one tick.
        assert!((a[0].position[0] - 2.).abs() < 1e-5);
        assert!((a[1].position[0] - 2.).abs() < 1e-5);
    }

    #[test]
    fn teleport_does_not_interpolate_particle_origins() {
        let mut scene = scene();
        scene.particle_emitters[0].autostart = true;
        scene.particle_emitters[0].settings.speed = [0., 0.];
        let mut particles = SceneParticles::new(&scene).unwrap();
        scene.objects[0].transform.position = [100., 0., 0.];
        particles.advance(&scene, 1. / 60.).unwrap();
        let mut out = Vec::new();
        particles.instances(&mut out);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|p| p.position[0] == 100.));
    }

    #[test]
    fn scene_particles_follow_objects_and_respect_start_and_restart() {
        let mut scene = scene();
        let mut particles = SceneParticles::new(&scene).unwrap();
        assert_eq!(particles.advance(&scene, 1. / 120.).unwrap().spawned, 0);
        scene.objects[0].transform.position = [1., 0., 0.];
        particles.advance(&scene, 0.1).unwrap();
        assert_eq!(particles.burst(1, 1).unwrap(), 1);
        let mut out = Vec::new();
        particles.instances(&mut out);
        assert_eq!(out[0].position, [1., 0., 0.]);
        particles.restart(1).unwrap();
        assert!(particles.advance(&scene, 0.1).unwrap().spawned > 0);
        particles.set_emitting(1, false).unwrap();
        assert_eq!(particles.advance(&scene, 0.1).unwrap().spawned, 0);
        scene.objects.clear();
        assert!(particles.advance(&scene, 0.1).is_err());
        assert!(particles.restart(99).is_err());
    }
}
