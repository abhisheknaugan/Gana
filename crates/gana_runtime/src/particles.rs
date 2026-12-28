type V = [f32; 3];
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn mul(a: V, s: f32) -> V {
    a.map(|v| v * s)
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> Option<V> {
    let n = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    (n.is_finite() && n > 1e-6).then(|| mul(a, 1. / n))
}

pub use gana_core::ParticleSettings as EmitterSettings;

#[derive(Clone, Copy, Debug)]
struct Particle {
    position: V,
    velocity: V,
    age: f32,
    lifetime: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleInstance {
    pub sprite: gana_core::ParticleSprite,
    pub sprite_texture_id: Option<u64>,
    pub position: V,
    pub size: f32,
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ParticleStep {
    pub steps: usize,
    pub spawned: usize,
    pub dropped_seconds: f64,
}

/// Deterministic fixed-step CPU particle simulation with a bounded pool.
pub struct ParticleEmitter {
    settings: EmitterSettings,
    particles: Vec<Particle>,
    seed: u64,
    random: u64,
    emission: f64,
    accumulator: f64,
    pub emitting: bool,
}
impl ParticleEmitter {
    pub fn new(settings: EmitterSettings, seed: u64) -> Result<Self, String> {
        settings.validate()?;
        Ok(Self {
            settings,
            particles: Vec::new(),
            seed: seed.max(1),
            random: seed.max(1),
            emission: 0.,
            accumulator: 0.,
            emitting: true,
        })
    }
    /// Stop spawning new particles. Existing particles continue to age and drain.
    pub fn stop(&mut self) {
        self.emitting = false;
    }

    /// Resume emission without disturbing live particles or the random sequence.
    pub fn resume(&mut self) {
        self.emitting = true;
    }

    /// Clear the pool and restart the original deterministic sequence.
    pub fn restart(&mut self) {
        self.particles.clear();
        self.random = self.seed;
        self.emission = 0.;
        self.accumulator = 0.;
        self.emitting = true;
    }

    pub fn live_count(&self) -> usize {
        self.particles.len()
    }

    pub(crate) fn validate_origin_shift(&self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid particle origin shift".into());
        }
        for particle in &self.particles {
            crate::spatial_origin::shifted_bounded_position(particle.position, delta)?;
        }
        Ok(())
    }

    /// Shift live particles without changing their velocity, age or random sequence.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        self.validate_origin_shift(delta)?;
        for particle in &mut self.particles {
            particle.position = std::array::from_fn(|i| particle.position[i] - delta[i]);
        }
        Ok(())
    }

    fn random(&mut self) -> f32 {
        let mut x = self.random;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.random = x;
        (x >> 40) as f32 / 16_777_216.
    }
    fn spawn(&mut self, origin: V, inherited_velocity: V) {
        let axis = unit(self.settings.direction).unwrap();
        let helper = if axis[1].abs() < 0.9 {
            [0., 1., 0.]
        } else {
            [1., 0., 0.]
        };
        let u = unit(cross(axis, helper)).unwrap();
        let v = cross(axis, u);
        let cos = 1. - self.random() * (1. - self.settings.cone_radians.cos());
        let sin = (1. - cos * cos).max(0.).sqrt();
        let angle = self.random() * std::f32::consts::TAU;
        let dir = add(
            mul(axis, cos),
            add(mul(u, sin * angle.cos()), mul(v, sin * angle.sin())),
        );
        let speed = self.settings.speed[0]
            + self.random() * (self.settings.speed[1] - self.settings.speed[0]);
        let lifetime = self.settings.lifetime[0]
            + self.random() * (self.settings.lifetime[1] - self.settings.lifetime[0]);
        // Uniform volume sampling in a sphere. A point emitter consumes no extra random values.
        let position = if self.settings.emission_radius > 0. {
            let z = self.random() * 2. - 1.;
            let angle = self.random() * std::f32::consts::TAU;
            let radius = self.random().cbrt() * self.settings.emission_radius;
            let horizontal = (1. - z * z).max(0.).sqrt();
            add(
                origin,
                mul(
                    [horizontal * angle.cos(), z, horizontal * angle.sin()],
                    radius,
                ),
            )
        } else {
            origin
        };
        self.particles.push(Particle {
            position,
            velocity: add(mul(dir, speed), inherited_velocity),
            age: 0.,
            lifetime,
        });
    }
    pub fn burst(&mut self, count: usize, origin: V) -> Result<usize, String> {
        self.burst_with_velocity(count, origin, [0.; 3])
    }

    /// Spawn particles inheriting the emitter's world-space velocity.
    pub fn burst_with_velocity(
        &mut self,
        count: usize,
        origin: V,
        velocity: V,
    ) -> Result<usize, String> {
        if !origin.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
            || !velocity.iter().all(|v| v.is_finite() && v.abs() <= 1e5)
        {
            return Err("Invalid emitter position".into());
        }
        let count = count.min(self.settings.capacity - self.particles.len());
        self.particles
            .try_reserve(count)
            .map_err(|_| "Insufficient memory for live particles")?;
        for _ in 0..count {
            self.spawn(origin, mul(velocity, self.settings.inherit_velocity));
        }
        Ok(count)
    }
    pub fn advance(&mut self, elapsed: f64, origin: V) -> Result<ParticleStep, String> {
        self.advance_with_velocity(elapsed, origin, [0.; 3])
    }

    /// Integrate existing particles and inherit velocity for newly emitted particles.
    pub fn advance_with_velocity(
        &mut self,
        elapsed: f64,
        origin: V,
        velocity: V,
    ) -> Result<ParticleStep, String> {
        self.advance_swept(elapsed, origin, origin, velocity)
    }

    /// Sample the emitter's linear world-space path at each particle simulation tick.
    /// Existing particles remain in world space. Catch-up is bounded as in advance.
    pub fn advance_swept(
        &mut self,
        elapsed: f64,
        start: V,
        end: V,
        velocity: V,
    ) -> Result<ParticleStep, String> {
        if !elapsed.is_finite()
            || elapsed < 0.
            || !start
                .iter()
                .chain(&end)
                .all(|v| v.is_finite() && v.abs() <= 1e9)
            || !velocity.iter().all(|v| v.is_finite() && v.abs() <= 1e5)
        {
            return Err("Invalid particle step".into());
        }
        const DT: f64 = 1. / 120.;
        let prior = self.accumulator;
        let total = prior + elapsed;
        let accepted = total.min(DT * 32.);
        let mut result = ParticleStep {
            dropped_seconds: total - accepted,
            ..Default::default()
        };
        self.accumulator = accepted;
        while self.accumulator + 1e-12 >= DT {
            let dt = DT as f32;
            let damping = (-self.settings.drag * dt).exp();
            self.particles.retain_mut(|p| {
                p.age += dt;
                if p.age >= p.lifetime {
                    return false;
                }
                p.velocity = mul(add(p.velocity, mul(self.settings.gravity, dt)), damping);
                p.position = add(p.position, mul(p.velocity, dt));
                p.position.iter().all(|v| v.is_finite())
            });
            if self.emitting {
                self.emission += f64::from(self.settings.rate) * DT;
                let requested = self.emission.floor() as usize;
                self.emission -= requested as f64;
                // The first tick may include fractional time from the previous call.
                let tick_time = ((result.steps as f64 + 1.) * DT - prior).max(0.);
                let t = if elapsed > 0. {
                    (tick_time / elapsed).clamp(0., 1.) as f32
                } else {
                    1.
                };
                let origin = std::array::from_fn(|i| start[i] + (end[i] - start[i]) * t);
                result.spawned += self.burst_with_velocity(requested, origin, velocity)?;
            }
            self.accumulator = (self.accumulator - DT).max(0.);
            result.steps += 1;
        }
        Ok(result)
    }
    pub fn instances(&self, output: &mut Vec<ParticleInstance>) {
        output.clear();
        self.append_instances(output);
    }

    /// Append extracted instances without replacing existing entries.
    pub fn append_instances(&self, output: &mut Vec<ParticleInstance>) {
        output.extend(self.particles.iter().map(|p| {
            let t = (p.age / p.lifetime).clamp(0., 1.);
            ParticleInstance {
                sprite: self.settings.sprite,
                sprite_texture_id: self
                    .settings
                    .sprite_texture
                    .as_ref()
                    .map(|t| t.content_id()),
                position: p.position,
                size: self.settings.size[0] * (1. - t) + self.settings.size[1] * t,
                color: std::array::from_fn(|i| {
                    self.settings.color_start[i] * (1. - t) + self.settings.color_end[i] * t
                }),
            }
        }));
    }

    /// Fill instances in back-to-front view depth order for alpha blending.
    /// Equal depths preserve simulation order. Invalid views leave output unchanged.
    pub fn instances_back_to_front(
        &self,
        eye: V,
        forward: V,
        output: &mut Vec<ParticleInstance>,
    ) -> Result<(), String> {
        if !eye.iter().all(|v| v.is_finite() && v.abs() <= 1e9) {
            return Err("Invalid particle view position".into());
        }
        let forward = unit(forward).ok_or("Invalid particle view direction")?;
        self.instances(output);
        let depth = |p: &ParticleInstance| {
            (0..3)
                .map(|i| (p.position[i] - eye[i]) * forward[i])
                .sum::<f32>()
        };
        output.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        Ok(())
    }

    /// Conservative world bounds for camera-facing particle quads, or None when empty.
    pub fn bounds(&self) -> Option<[V; 2]> {
        let mut bounds: Option<[V; 2]> = None;
        for particle in &self.particles {
            let t = (particle.age / particle.lifetime).clamp(0., 1.);
            let size = self.settings.size[0] * (1. - t) + self.settings.size[1] * t;
            let radius = size * std::f32::consts::FRAC_1_SQRT_2;
            let b = bounds.get_or_insert([particle.position, particle.position]);
            for i in 0..3 {
                b[0][i] = b[0][i].min(particle.position[i] - radius);
                b[1][i] = b[1][i].max(particle.position[i] + radius);
            }
        }
        bounds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_particle_capacity_allocates_only_for_live_particles() {
        let mut emitter = ParticleEmitter::new(
            EmitterSettings {
                capacity: 1_000_001,
                ..Default::default()
            },
            1,
        )
        .unwrap();
        assert_eq!(emitter.particles.capacity(), 0);
        assert_eq!(emitter.burst(100_001, [0.; 3]).unwrap(), 100_001);
        assert_eq!(emitter.live_count(), 100_001);
        assert!(emitter.particles.capacity() < 1_000_001);
    }
    #[test]
    fn extracted_particles_keep_the_custom_sprite_identity() {
        let texture = gana_core::Texture::new(1, 1, vec![255; 4]).unwrap();
        let id = texture.content_id();
        let mut emitter = ParticleEmitter::new(
            EmitterSettings {
                sprite_texture: Some(texture),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        emitter.burst(2, [0.; 3]).unwrap();
        let mut instances = Vec::new();
        emitter.instances(&mut instances);
        assert_eq!(instances.len(), 2);
        assert!(instances.iter().all(|p| p.sprite_texture_id == Some(id)));
    }

    #[test]
    fn transparent_instances_sort_by_view_depth_without_mutating_simulation() {
        let mut emitter = ParticleEmitter::new(EmitterSettings::default(), 1).unwrap();
        emitter.burst(1, [0., 0., 2.]).unwrap();
        emitter.burst(1, [100., 0., 1.]).unwrap();
        emitter.burst(1, [0., 0., 3.]).unwrap();
        let mut out = Vec::new();
        emitter
            .instances_back_to_front([0.; 3], [0., 0., 2.], &mut out)
            .unwrap();
        assert_eq!(
            out.iter().map(|p| p.position[2]).collect::<Vec<_>>(),
            vec![3., 2., 1.]
        );
        let sorted = out.clone();
        assert!(emitter
            .instances_back_to_front([0.; 3], [0.; 3], &mut out)
            .is_err());
        assert_eq!(out, sorted);
        emitter.instances(&mut out);
        assert_eq!(
            out.iter().map(|p| p.position[2]).collect::<Vec<_>>(),
            vec![2., 1., 3.]
        );
    }

    #[test]
    fn restart_replays_seed_and_stop_drains_particles() {
        let mut emitter = ParticleEmitter::new(
            EmitterSettings {
                rate: 120.,
                lifetime: [0.05, 0.05],
                ..Default::default()
            },
            42,
        )
        .unwrap();
        emitter.advance(0.025, [0.; 3]).unwrap();
        let mut original = Vec::new();
        emitter.instances(&mut original);
        assert!(!original.is_empty());
        emitter.stop();
        let count = emitter.live_count();
        let step = emitter.advance(0.01, [0.; 3]).unwrap();
        assert_eq!(step.spawned, 0);
        assert!(emitter.live_count() <= count);
        emitter.advance(0.1, [0.; 3]).unwrap();
        assert_eq!(emitter.live_count(), 0);
        emitter.restart();
        emitter.advance(0.025, [0.; 3]).unwrap();
        let mut replay = Vec::new();
        emitter.instances(&mut replay);
        assert_eq!(original, replay);
        emitter.stop();
        emitter.resume();
        assert!(emitter.emitting);
    }

    #[test]
    fn particles_inherit_emitter_motion() {
        let settings = EmitterSettings {
            rate: 0.,
            gravity: [0.; 3],
            ..Default::default()
        };
        let mut a = ParticleEmitter::new(settings.clone(), 42).unwrap();
        let mut b = ParticleEmitter::new(settings, 42).unwrap();
        a.burst(1, [0.; 3]).unwrap();
        b.burst_with_velocity(1, [0.; 3], [12., 0., 0.]).unwrap();
        a.advance(1. / 120., [0.; 3]).unwrap();
        b.advance(1. / 120., [0.; 3]).unwrap();
        let (mut x, mut y) = (Vec::new(), Vec::new());
        a.instances(&mut x);
        b.instances(&mut y);
        assert!((y[0].position[0] - x[0].position[0] - 0.1).abs() < 1e-6);
        assert!(a.burst_with_velocity(1, [0.; 3], [f32::NAN; 3]).is_err());
    }

    #[test]
    fn particle_bounds_include_quad_corners() {
        let mut emitter = ParticleEmitter::new(
            EmitterSettings {
                size: [2., 2.],
                ..Default::default()
            },
            1,
        )
        .unwrap();
        assert!(emitter.bounds().is_none());
        emitter.burst(1, [3., 4., 5.]).unwrap();
        let [min, max] = emitter.bounds().unwrap();
        assert!(min[0] < 2. && max[0] > 4.);
        assert!(min[2] < 4. && max[2] > 6.);
    }
    #[test]
    fn emission_radius_samples_a_deterministic_sphere_volume() {
        let settings = EmitterSettings {
            capacity: 10_000,
            rate: 0.,
            emission_radius: 4.,
            ..Default::default()
        };
        let mut a = ParticleEmitter::new(settings.clone(), 42).unwrap();
        let mut b = ParticleEmitter::new(settings, 42).unwrap();
        a.burst(10_000, [3., 2., 1.]).unwrap();
        b.burst(10_000, [3., 2., 1.]).unwrap();
        let (mut x, mut y) = (Vec::new(), Vec::new());
        a.instances(&mut x);
        b.instances(&mut y);
        assert_eq!(x, y);
        let distances: Vec<f32> = x
            .iter()
            .map(|p| {
                (0..3)
                    .map(|i| (p.position[i] - [3., 2., 1.][i]).powi(2))
                    .sum()
            })
            .collect();
        assert!(distances.iter().all(|d| *d <= 16.001));
        let mean = distances.iter().sum::<f32>() / distances.len() as f32;
        assert!((mean - 9.6).abs() < 0.3);
    }

    #[test]
    fn inherited_velocity_scales_burst_motion() {
        for factor in [0., 0.5, 2.] {
            let mut emitter = ParticleEmitter::new(
                EmitterSettings {
                    inherit_velocity: factor,
                    speed: [0., 0.],
                    gravity: [0.; 3],
                    lifetime: [1., 1.],
                    rate: 0.,
                    ..Default::default()
                },
                42,
            )
            .unwrap();
            emitter
                .burst_with_velocity(1, [0.; 3], [12., 0., 0.])
                .unwrap();
            emitter.advance(1. / 120., [0.; 3]).unwrap();
            let mut out = Vec::new();
            emitter.instances(&mut out);
            assert!((out[0].position[0] - factor * 0.1).abs() < 1e-5);
        }
        assert!(ParticleEmitter::new(
            EmitterSettings {
                inherit_velocity: 2.1,
                ..Default::default()
            },
            1
        )
        .is_err());
    }

    #[test]
    fn deterministic_fixed_steps_and_bounded_capacity() {
        let config = EmitterSettings {
            capacity: 4,
            rate: 120.,
            ..Default::default()
        };
        let mut a = ParticleEmitter::new(config.clone(), 42).unwrap();
        let mut b = ParticleEmitter::new(config, 42).unwrap();
        a.advance(1. / 30., [0.; 3]).unwrap();
        for _ in 0..4 {
            b.advance(1. / 120., [0.; 3]).unwrap();
        }
        let (mut x, mut y) = (Vec::new(), Vec::new());
        a.instances(&mut x);
        b.instances(&mut y);
        assert_eq!(x, y);
        assert_eq!(x.len(), 4);
        assert_eq!(a.burst(20, [0.; 3]).unwrap(), 0);
        assert!(a.advance(10., [0.; 3]).unwrap().dropped_seconds > 9.);
    }
}
