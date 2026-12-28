//! Scene-owned particle settings shared by authoring and runtime systems.
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticleSprite {
    #[default]
    Square,
    Soft,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParticleSettings {
    pub sprite: ParticleSprite,
    /// Optional embedded sprite image, overriding the procedural sprite.
    pub sprite_texture: Option<crate::Texture>,
    pub capacity: usize,
    pub rate: f32,
    pub lifetime: [f32; 2],
    pub speed: [f32; 2],
    pub direction: [f32; 3],
    pub cone_radians: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    pub inherit_velocity: f32,
    pub emission_radius: f32,
    pub size: [f32; 2],
    pub color_start: [f32; 4],
    pub color_end: [f32; 4],
}
impl Default for ParticleSettings {
    fn default() -> Self {
        Self {
            sprite: ParticleSprite::Square,
            sprite_texture: None,
            capacity: 4096,
            rate: 40.,
            lifetime: [0.5, 1.5],
            speed: [1., 3.],
            direction: [0., 1., 0.],
            cone_radians: 0.4,
            gravity: [0., -9.81, 0.],
            drag: 0.,
            inherit_velocity: 1.,
            emission_radius: 0.,
            size: [0.1, 0.01],
            color_start: [1.; 4],
            color_end: [1., 1., 1., 0.],
        }
    }
}
impl ParticleSettings {
    pub fn validate(&self) -> Result<(), String> {
        let range = |r: [f32; 2]| r.iter().all(|v| v.is_finite()) && r[0] >= 0. && r[1] >= r[0];
        if self
            .sprite_texture
            .as_ref()
            .is_some_and(|t| t.width() > 256 || t.height() > 256)
        {
            return Err("Particle sprite texture must be at most 256 by 256 pixels".into());
        }
        if self.capacity == 0
            || !self.rate.is_finite()
            || !(0. ..=1e6).contains(&self.rate)
            || !range(self.lifetime)
            || self.lifetime[0] < 1e-4
            || self.lifetime[1] > 3600.
            || !range(self.speed)
            || self.speed[1] > 1e5
            || !self
                .direction
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 1e5)
            || self
                .direction
                .iter()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>()
                <= 1e-12
            || !self.cone_radians.is_finite()
            || !(0. ..=std::f32::consts::PI).contains(&self.cone_radians)
            || !self.gravity.iter().all(|v| v.is_finite() && v.abs() <= 1e5)
            || !self.emission_radius.is_finite()
            || !(0. ..=1e4).contains(&self.emission_radius)
            || !self.inherit_velocity.is_finite()
            || !(0. ..=2.).contains(&self.inherit_velocity)
            || !self.drag.is_finite()
            || !(0. ..=100.).contains(&self.drag)
            || !self
                .size
                .iter()
                .all(|v| v.is_finite() && (0. ..=1e4).contains(v))
            || !self
                .color_start
                .iter()
                .chain(&self.color_end)
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
        {
            return Err("Invalid particle emitter settings".into());
        }
        Ok(())
    }
}

/// One particle emitter attached to a scene object.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneParticleEmitter {
    pub object: u64,
    pub seed: u64,
    pub autostart: bool,
    pub settings: ParticleSettings,
}

impl crate::Scene {
    pub fn validate_particles(&self) -> Result<(), String> {
        let objects: HashSet<_> = self.objects.iter().map(|o| o.id).collect();
        let mut seen = HashSet::new();
        let mut capacity = 0usize;
        for emitter in &self.particle_emitters {
            emitter.settings.validate()?;
            if !objects.contains(&emitter.object) || !seen.insert(emitter.object) {
                return Err("Invalid or duplicate particle emitter object".into());
            }
            capacity = capacity
                .checked_add(emitter.settings.capacity)
                .ok_or("Particle capacity overflow")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        scene_io, ParticleSettings, Scene, SceneObject, SceneParticleEmitter, WorldSceneCells,
    };

    #[test]
    fn particle_scene_exceeds_legacy_emitter_and_capacity_limits() {
        let mut scene = Scene::default();
        for id in 1..=257 {
            scene.objects.push(SceneObject {
                id,
                name: format!("Effect {id}"),
                parent: None,
                mesh: None,
                material: None,
                transform: Default::default(),
            });
            scene.particle_emitters.push(SceneParticleEmitter {
                object: id,
                seed: id,
                autostart: false,
                settings: ParticleSettings {
                    capacity: 100_001,
                    ..Default::default()
                },
            });
        }
        let text = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
    }

    #[test]
    fn particle_scene_round_trips_and_partitions() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            name: "Effect".into(),
            parent: None,
            mesh: None,
            material: None,
            transform: Default::default(),
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: true,
            settings: ParticleSettings {
                rate: 12.5,
                sprite_texture: Some(
                    crate::Texture::new(2, 1, vec![255, 0, 0, 128, 0, 255, 0, 255]).unwrap(),
                ),
                ..Default::default()
            },
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 53"));
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let split = WorldSceneCells::split(&scene, 32.).unwrap();
        assert!(split.global.particle_emitters.is_empty());
        let combined = WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined.particle_emitters, scene.particle_emitters);
        scene
            .particle_emitters
            .push(scene.particle_emitters[0].clone());
        assert!(scene.validate_particles().is_err());
        scene.particle_emitters.pop();
        scene.particle_emitters[0].settings.rate = f32::NAN;
        assert!(scene_io::encode(&scene).is_err());
    }

    #[test]
    fn repeated_particle_textures_are_shared_in_scene_files() {
        let mut scene = Scene::default();
        for id in 1..=3 {
            scene.objects.push(SceneObject {
                id,
                name: format!("Effect {id}"),
                parent: None,
                mesh: None,
                material: None,
                transform: Default::default(),
            });
            scene.particle_emitters.push(SceneParticleEmitter {
                object: id,
                seed: id,
                autostart: true,
                settings: ParticleSettings {
                    sprite_texture: Some(crate::Texture::new(1, 1, vec![1, 2, 3, 4]).unwrap()),
                    ..Default::default()
                },
            });
        }
        let text = scene_io::encode(&scene).unwrap();
        assert_eq!(text.matches("texture:1:1:01020304").count(), 1);
        assert_eq!(text.matches("texture-ref:").count(), 2);
        let decoded = scene_io::decode(&text).unwrap();
        assert_eq!(decoded, scene);
        let pixels = |i: usize| {
            decoded.particle_emitters[i]
                .settings
                .sprite_texture
                .as_ref()
                .unwrap()
                .pixels()
                .as_ptr()
        };
        assert_eq!(pixels(0), pixels(1));
        assert!(scene_io::decode(&text.replace("texture-ref:", "texture-ref:0")).is_err());
        assert!(scene_io::decode(&text.replace("gana-scene 53", "gana-scene 39")).is_err());
        let mut single = scene.clone();
        single.objects.truncate(1);
        single.particle_emitters.truncate(1);
        let legacy = scene_io::encode(&single)
            .unwrap()
            .replace("gana-scene 53", "gana-scene 39");
        assert_eq!(scene_io::decode(&legacy).unwrap(), single);
    }

    #[test]
    fn custom_sprite_rejects_invalid_data_and_changes_prefab_hash() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            name: "Effect".into(),
            parent: None,
            mesh: None,
            material: None,
            transform: Default::default(),
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 1,
            autostart: true,
            settings: ParticleSettings {
                sprite_texture: Some(crate::Texture::new(1, 1, vec![1, 2, 3, 4]).unwrap()),
                ..Default::default()
            },
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.contains("texture:1:1:01020304"));
        assert!(
            scene_io::decode(&encoded.replace("texture:1:1:01020304", "texture:1:1:0102030z"))
                .is_err()
        );
        assert!(scene_io::decode(
            &encoded.replace("texture:1:1:01020304", "texture:257:1:01020304")
        )
        .is_err());
        let mut changed = scene.particle_emitters[0].clone();
        changed.settings.sprite_texture = None;
        assert_ne!(
            crate::prefab::particle_hash(Some(&changed)),
            crate::prefab::particle_hash(Some(&scene.particle_emitters[0]))
        );
        changed.settings.sprite_texture =
            Some(crate::Texture::new(257, 1, vec![0; 257 * 4]).unwrap());
        assert!(changed.settings.validate().is_err());
    }

    #[test]
    fn soft_sprite_round_trips_and_legacy_defaults_to_square() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            name: "Effect".into(),
            parent: None,
            mesh: None,
            material: None,
            transform: Default::default(),
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: true,
            settings: ParticleSettings {
                sprite: crate::ParticleSprite::Soft,
                ..Default::default()
            },
        });
        let soft_hash = crate::prefab::particle_hash(Some(&scene.particle_emitters[0]));
        let mut square = scene.particle_emitters[0].clone();
        square.settings.sprite = crate::ParticleSprite::Square;
        assert_ne!(soft_hash, crate::prefab::particle_hash(Some(&square)));
        let encoded = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let legacy = encoded.replace("gana-scene 53", "gana-scene 35");
        assert!(scene_io::decode(&legacy).is_err());
        let legacy = legacy.replace(" soft\n", "\n");
        assert_eq!(
            scene_io::decode(&legacy).unwrap().particle_emitters[0]
                .settings
                .sprite,
            crate::ParticleSprite::Square
        );
    }

    #[test]
    fn emission_radius_round_trips_and_defaults_for_legacy() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            name: "Effect".into(),
            parent: None,
            mesh: None,
            material: None,
            transform: Default::default(),
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: true,
            settings: ParticleSettings {
                emission_radius: 2.5,
                inherit_velocity: 0.5,
                sprite: crate::ParticleSprite::Soft,
                ..Default::default()
            },
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let legacy = encoded.replace("gana-scene 53", "gana-scene 37");
        assert!(scene_io::decode(&legacy).is_err());
        let legacy = legacy.replace(" radius:2.5", "");
        assert_eq!(
            scene_io::decode(&legacy).unwrap().particle_emitters[0]
                .settings
                .emission_radius,
            0.
        );
        assert!(scene_io::decode(&encoded.replace("radius:2.5", "radius:-1")).is_err());
        let mut point = scene.particle_emitters[0].clone();
        point.settings.emission_radius = 0.;
        assert_ne!(
            crate::prefab::particle_hash(Some(&point)),
            crate::prefab::particle_hash(Some(&scene.particle_emitters[0]))
        );
    }

    #[test]
    fn inherited_velocity_round_trips_and_defaults_for_legacy() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            name: "Effect".into(),
            parent: None,
            mesh: None,
            material: None,
            transform: Default::default(),
        });
        scene.particle_emitters.push(SceneParticleEmitter {
            object: 1,
            seed: 42,
            autostart: true,
            settings: ParticleSettings {
                sprite: crate::ParticleSprite::Soft,
                inherit_velocity: 0.25,
                ..Default::default()
            },
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.contains("inherit:0.25"));
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let old = encoded.replace("gana-scene 53", "gana-scene 36");
        assert!(scene_io::decode(&old).is_err());
        let old = old.replace(" inherit:0.25", "");
        assert_eq!(
            scene_io::decode(&old).unwrap().particle_emitters[0]
                .settings
                .inherit_velocity,
            1.
        );
        assert!(scene_io::decode(&encoded.replace("inherit:0.25", "inherit:NaN")).is_err());
    }

    #[test]
    fn particle_records_reject_invalid_values_and_old_versions() {
        let mut scene = Scene::default();
        assert!(crate::scene_particle_io::decode_line(
            "particle-emitter 1",
            &mut scene,
            36,
            &mut Default::default()
        )
        .is_err());
        assert!(scene_io::decode("gana-scene 33\nparticle-emitter 1\n").is_err());
    }
}
