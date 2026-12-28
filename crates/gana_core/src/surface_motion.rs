#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterWave {
    pub direction: [f32; 2],
    pub amplitude: f32,
    pub wavelength: f32,
    pub speed: f32,
    pub phase: f32,
}

/// Sum of travelling waves on an XZ surface.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterWaves {
    waves: Vec<WaterWave>,
}
impl Default for WaterWaves {
    fn default() -> Self {
        Self::gentle()
    }
}

impl WaterWaves {
    /// Maximum spectrum size supported by the current material shader.
    pub const MAX_WAVES: usize = 16;

    pub fn waves(&self) -> &[WaterWave] {
        &self.waves
    }

    fn temporal_phase(wave: &WaterWave, time: f64) -> Result<f64, String> {
        let phase = f64::from(wave.phase)
            - std::f64::consts::TAU / f64::from(wave.wavelength) * f64::from(wave.speed) * time;
        if !phase.is_finite() {
            return Err("Water phase overflow".into());
        }
        Ok(phase.rem_euclid(std::f64::consts::TAU))
    }

    /// Bounded phase offsets for rendering the same field as `sample`.
    /// Reduction occurs in f64 before conversion to GPU precision.
    pub fn phases_at(&self, time: f64) -> Result<Vec<f32>, String> {
        let mut phases = vec![0.; self.waves.len()];
        self.write_phases_at(time, &mut phases)?;
        Ok(phases)
    }

    /// Write phase offsets into caller-owned storage for repeated rendering.
    pub fn write_phases_at(&self, time: f64, phases: &mut [f32]) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid water time".into());
        }
        if phases.len() != self.waves.len() {
            return Err("Water phase count does not match wave count".into());
        }
        for (wave, phase) in self.waves.iter().zip(phases) {
            *phase = Self::temporal_phase(wave, time)? as f32;
        }
        Ok(())
    }

    /// Scale wavelengths together while preserving their relative proportions.
    pub fn scaled_wavelengths(&self, factor: f32) -> Result<Self, String> {
        if !factor.is_finite() || factor <= 0. {
            return Err("Invalid water wavelength scale".into());
        }
        let mut waves = self.waves.clone();
        for wave in &mut waves {
            wave.wavelength *= factor;
        }
        Self::new(waves)
    }

    /// Rotate all wave directions in the local XZ plane by radians.
    pub fn rotated(&self, radians: f32) -> Result<Self, String> {
        if !radians.is_finite() {
            return Err("Invalid water wave rotation".into());
        }
        let (sin, cos) = radians.sin_cos();
        let mut waves = self.waves.clone();
        for wave in &mut waves {
            let [x, z] = wave.direction;
            wave.direction = [cos * x - sin * z, sin * x + cos * z];
        }
        Self::new(waves)
    }

    /// Shared gentle wave preset for editor and runtime previews.
    pub fn gentle() -> Self {
        Self::new(vec![
            WaterWave {
                direction: [1., 0.3],
                amplitude: 0.012,
                wavelength: 0.4,
                speed: 0.08,
                phase: 0.,
            },
            WaterWave {
                direction: [-0.4, 1.],
                amplitude: 0.006,
                wavelength: 0.21,
                speed: 0.05,
                phase: 1.,
            },
        ])
        .expect("Valid gentle water waves")
    }

    pub fn new(mut waves: Vec<WaterWave>) -> Result<Self, String> {
        if waves.len() > Self::MAX_WAVES {
            return Err("Too many water waves".into());
        }
        for wave in &mut waves {
            let length = wave.direction.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite()
                || length < 1e-6
                || !wave.amplitude.is_finite()
                || wave.amplitude.abs() > 1e4
                || !wave.wavelength.is_finite()
                || !(0.01..=1e6).contains(&wave.wavelength)
                || !wave.speed.is_finite()
                || wave.speed.abs() > 1e4
                || !wave.phase.is_finite()
            {
                return Err("Invalid water wave".into());
            }
            // Preserve already normalized values when reading a saved scene.
            if (length - 1.).abs() > 1e-6 {
                wave.direction = wave.direction.map(|v| v / length);
            }
        }
        Ok(Self { waves })
    }
    /// Height and upward normal at a horizontal position and time in seconds.
    pub fn sample(&self, x: f32, z: f32, time: f64) -> Result<(f32, [f32; 3]), String> {
        if !x.is_finite() || !z.is_finite() || !time.is_finite() {
            return Err("Invalid wave sample".into());
        }
        let (mut height, mut dx, mut dz) = (0., 0., 0.);
        for wave in &self.waves {
            let k = std::f64::consts::TAU / f64::from(wave.wavelength);
            let phase = k
                * (f64::from(x) * f64::from(wave.direction[0])
                    + f64::from(z) * f64::from(wave.direction[1]))
                + Self::temporal_phase(wave, time)?;
            if !phase.is_finite() {
                return Err("Water phase overflow".into());
            }
            let (s, c) = phase.sin_cos();
            height += wave.amplitude * s as f32;
            let slope = wave.amplitude * k as f32 * c as f32;
            dx += slope * wave.direction[0];
            dz += slope * wave.direction[1];
        }
        let length = (dx * dx + 1. + dz * dz).sqrt();
        Ok((height, [-dx / length, 1. / length, -dz / length]))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VegetationWind {
    pub wind: [f32; 3],
    pub gust: f32,
}
impl VegetationWind {
    /// Bend vertices increasingly toward the canopy. The root remains fixed.
    pub fn deform(
        self,
        position: [f32; 3],
        height_fraction: f32,
        time: f64,
    ) -> Result<[f32; 3], String> {
        if !position
            .iter()
            .chain(&self.wind)
            .all(|v| v.is_finite() && v.abs() <= 1e6)
            || !height_fraction.is_finite()
            || !(0. ..=1.).contains(&height_fraction)
            || !self.gust.is_finite()
            || !(0. ..=1.).contains(&self.gust)
            || !time.is_finite()
        {
            return Err("Invalid vegetation wind sample".into());
        }
        let phase = f64::from(position[0]) * 0.13 + f64::from(position[2]) * 0.17 + time * 1.7;
        if !phase.is_finite() {
            return Err("Wind phase overflow".into());
        }
        let gust = 1. + self.gust * phase.sin() as f32;
        let bend = height_fraction * height_fraction * gust;
        Ok(std::array::from_fn(|i| position[i] + self.wind[i] * bend))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_phases_match_samples_after_long_sessions() {
        let waves = WaterWaves::gentle();
        for time in [0., 0.125, -7., 1e9, 1e9 + 1. / 60.] {
            let phases = waves.phases_at(time).unwrap();
            let (height, normal) = waves.sample(0.17, -0.31, time).unwrap();
            let (mut h, mut dx, mut dz) = (0., 0., 0.);
            for (wave, phase) in waves.waves().iter().zip(phases) {
                assert!((0. ..=std::f32::consts::TAU).contains(&phase));
                let k = std::f32::consts::TAU / wave.wavelength;
                let p = k * (0.17 * wave.direction[0] - 0.31 * wave.direction[1]) + phase;
                let (s, c) = p.sin_cos();
                h += wave.amplitude * s;
                dx += wave.amplitude * k * c * wave.direction[0];
                dz += wave.amplitude * k * c * wave.direction[1];
            }
            let length = (dx * dx + 1. + dz * dz).sqrt();
            let gpu_normal = [-dx / length, 1. / length, -dz / length];
            assert!((height - h).abs() < 1e-6);
            assert!(normal
                .into_iter()
                .zip(gpu_normal)
                .all(|(a, b)| (a - b).abs() < 1e-6));
        }
        assert_ne!(
            waves.phases_at(1e9).unwrap(),
            waves.phases_at(1e9 + 1. / 60.).unwrap()
        );
        assert!(waves.phases_at(f64::NAN).is_err());
        assert!(waves.write_phases_at(0., &mut [0.]).is_err());
        assert!(WaterWaves::new(vec![])
            .unwrap()
            .phases_at(f64::INFINITY)
            .is_err());
    }

    #[test]
    #[ignore = "Synthetic water phase upload preparation benchmark"]
    fn water_phase_packing_benchmark() {
        let wave = WaterWaves::gentle().waves()[0];
        let waves = WaterWaves::new(vec![wave; 16]).unwrap();
        let mut phases = [0.; 16];
        let start = std::time::Instant::now();
        for frame in 0..100_000 {
            waves
                .write_phases_at(frame as f64 / 60., &mut phases)
                .unwrap();
            std::hint::black_box(&phases);
        }
        println!(
            "Water phase packing 16 waves, 100000 frames: {:?}",
            start.elapsed()
        );
    }
    #[test]
    fn wave_transforms_preserve_relative_properties_and_reject_invalid_inputs() {
        let waves = WaterWaves::gentle();
        let scaled = waves.scaled_wavelengths(2.).unwrap();
        for (before, after) in waves.waves().iter().zip(scaled.waves()) {
            assert_eq!(after.wavelength, before.wavelength * 2.);
            assert_eq!(after.direction, before.direction);
            assert_eq!(after.amplitude, before.amplitude);
        }
        let rotated = waves.rotated(std::f32::consts::FRAC_PI_2).unwrap();
        for (before, after) in waves.waves().iter().zip(rotated.waves()) {
            assert!((after.direction[0] + before.direction[1]).abs() < 1e-5);
            assert!((after.direction[1] - before.direction[0]).abs() < 1e-5);
            assert_eq!(after.wavelength, before.wavelength);
        }
        assert!(waves.scaled_wavelengths(0.).is_err());
        assert!(waves.scaled_wavelengths(f32::NAN).is_err());
        assert!(waves.scaled_wavelengths(1e-4).is_err());
        assert!(waves.rotated(f32::INFINITY).is_err());
        assert!(WaterWaves::new(vec![])
            .unwrap()
            .rotated(1.)
            .unwrap()
            .waves()
            .is_empty());
    }
    #[test]
    fn waves_have_analytic_normals_and_fixed_roots() {
        let waves = WaterWaves::new(vec![WaterWave {
            direction: [1., 0.],
            amplitude: 1.,
            wavelength: std::f32::consts::TAU,
            speed: 1.,
            phase: 0.,
        }])
        .unwrap();
        let (h, n) = waves.sample(0., 0., 0.).unwrap();
        assert_eq!(h, 0.);
        assert!((n[0] + std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        let wind = VegetationWind {
            wind: [1., 0., 0.],
            gust: 0.5,
        };
        assert_eq!(wind.deform([1., 2., 3.], 0., 1.).unwrap(), [1., 2., 3.]);
    }
}
