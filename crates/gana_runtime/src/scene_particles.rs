//! Runtime playback of object-attached scene particle emitters.
use crate::{ParticleEmitter, ParticleInstance, ParticleStep};
use gana_core::Scene;
use std::collections::HashMap;

struct Effect {
    object: u64,
    position: [f32; 3],
    velocity: [f32; 3],
    emitter: ParticleEmitter,
}

/// A snapshot of scene emitter settings. Transform changes are sampled on advance.
pub struct SceneParticles {
    effects: Vec<Effect>,
    scratch: Vec<ParticleInstance>,
}

impl SceneParticles {
    pub fn new(scene: &Scene) -> Result<Self, String> {
        scene.validate_particles()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(scene.world_transforms()?)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        let mut effects = Vec::with_capacity(scene.particle_emitters.len());
        for config in &scene.particle_emitters {
            let position = positions[&config.object];
            if !valid_position(position) {
                return Err("Invalid particle emitter world position".into());
            }
            let mut emitter = ParticleEmitter::new(config.settings.clone(), config.seed)?;
            if !config.autostart {
                emitter.stop();
            }
            effects.push(Effect {
                object: config.object,
                position,
                velocity: [0.; 3],
                emitter,
            });
        }
        Ok(Self {
            effects,
            scratch: Vec::new(),
        })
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
            effect.velocity = if speed.is_finite() && speed <= 1000. {
                velocity
            } else {
                [0.; 3]
            };
            effect.position = position;
            let step = effect
                .emitter
                .advance_with_velocity(elapsed, position, effect.velocity)?;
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

    /// Extract all instances for a renderer. The caller owns the output buffer.
    pub fn instances(&mut self, output: &mut Vec<ParticleInstance>) {
        output.clear();
        for effect in &self.effects {
            effect.emitter.instances(&mut self.scratch);
            output.extend_from_slice(&self.scratch);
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
