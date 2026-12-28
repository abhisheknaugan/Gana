use super::HeightField;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainNoise {
    pub seed: u64,
    pub amplitude: f32,
    pub wavelength: f32,
    pub octaves: u32,
    pub persistence: f32,
}

impl Default for TerrainNoise {
    fn default() -> Self {
        Self {
            seed: 0,
            amplitude: 8.,
            wavelength: 32.,
            octaves: 4,
            persistence: 0.5,
        }
    }
}

fn lattice(x: i64, z: i64, seed: u64) -> f64 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (z as u64).wrapping_mul(0xd1b54a32d192ed03);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
    h ^= h >> 31;
    (h >> 11) as f64 / ((1u64 << 53) - 1) as f64 * 2. - 1.
}

fn noise(x: f64, z: f64, seed: u64) -> f64 {
    let (ix, iz) = (x.floor() as i64, z.floor() as i64);
    let smooth = |t: f64| t * t * t * (t * (t * 6. - 15.) + 10.);
    let (tx, tz) = (smooth(x - ix as f64), smooth(z - iz as f64));
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    lerp(
        lerp(lattice(ix, iz, seed), lattice(ix + 1, iz, seed), tx),
        lerp(lattice(ix, iz + 1, seed), lattice(ix + 1, iz + 1, seed), tx),
        tz,
    )
}

impl HeightField {
    /// Generate a continuous alpine basin in world coordinates. Domain-warped
    /// ridges surround a glacial lake; aligned tiles sample the same field.
    pub fn generate_alpine_at(
        &mut self,
        seed: u64,
        center: [f64; 2],
        basin: [f64; 2],
        radius: f64,
    ) -> Result<(), String> {
        if center
            .iter()
            .chain(&basin)
            .any(|v| !v.is_finite() || v.abs() > 1e9)
            || !radius.is_finite()
            || !(10.0..=1e6).contains(&radius)
        {
            return Err("Invalid alpine terrain coordinates or radius".into());
        }
        let mut heights = Vec::with_capacity(self.width * self.depth);
        for z in 0..self.depth {
            for x in 0..self.width {
                let p = self.grid_position(x, z);
                let (wx, wz) = (center[0] + f64::from(p[0]), center[1] + f64::from(p[2]));
                let u = wx / radius;
                let v = wz / radius;
                let a = u + noise(u * 0.43, v * 0.43, seed) * 0.65;
                let b = v + noise(u * 0.43 + 31., v * 0.43, seed ^ 91) * 0.65;
                let mut ridge = 0.;
                let mut weight = 1.;
                let mut frequency = 0.65;
                for octave in 0..6 {
                    let n =
                        1. - noise(a * frequency, b * frequency, seed.wrapping_add(octave)).abs();
                    ridge += n * n * weight;
                    frequency *= 2.07;
                    weight *= 0.49;
                }
                let dx = (wx - basin[0]) / (radius * 1.1);
                let dz = (wz - basin[1]) / (radius * 0.72);
                let distance = (dx * dx + dz * dz).sqrt();
                let shore = ((distance - 0.72) / 0.52).clamp(0., 1.);
                let shore = shore * shore * (3. - 2. * shore);
                let detail = noise(wx / 95., wz / 95., seed ^ 0x9341) * 8.;
                let floor = -35. + distance.min(1.) * 24.;
                let mountain = 45. + 390. * (ridge / 1.96).powi(3) + detail;
                heights.push((floor + (mountain - floor) * shore) as f32);
            }
        }
        self.heights = Arc::from(heights);
        Ok(())
    }
    /// Replace heights with deterministic fractal value noise, keeping paint and layers.
    pub fn generate_noise(&mut self, settings: TerrainNoise) -> Result<(), String> {
        self.generate_noise_at(settings, [0.; 2])
    }

    /// Sample the same noise field in world XZ coordinates. Adjacent translated
    /// heightfields share identical border samples when their grids align.
    pub fn generate_noise_at(
        &mut self,
        settings: TerrainNoise,
        center: [f64; 2],
    ) -> Result<(), String> {
        if center.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
            return Err("Invalid terrain noise origin".into());
        }
        if !(0. ..=1000.).contains(&settings.amplitude)
            || !(0.01..=1_000_000.).contains(&settings.wavelength)
            || !(1..=8).contains(&settings.octaves)
            || !(0. ..=1.).contains(&settings.persistence)
        {
            return Err("Invalid terrain noise settings".into());
        }
        let mut heights = Vec::with_capacity(self.width * self.depth);
        for z in 0..self.depth {
            for x in 0..self.width {
                let p = self.grid_position(x, z);
                let (mut frequency, mut weight, mut sum, mut total) = (1., 1., 0., 0.);
                for octave in 0..settings.octaves {
                    let scale = frequency / f64::from(settings.wavelength);
                    sum += noise(
                        (f64::from(p[0]) + center[0]) * scale,
                        (f64::from(p[2]) + center[1]) * scale,
                        settings.seed.wrapping_add(u64::from(octave)),
                    ) * weight;
                    total += weight;
                    frequency *= 2.;
                    weight *= f64::from(settings.persistence);
                }
                heights.push((sum / total * f64::from(settings.amplitude)) as f32);
            }
        }
        self.heights = Arc::from(heights);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HeightField;

    #[test]
    fn terrain_noise_is_seeded_bounded_and_preserves_paint() {
        let mut field = HeightField::new(33, 33, 1., vec![0.; 33 * 33]).unwrap();
        field.paint([0., 0.], 4., 1., 2).unwrap();
        let weights = field.paint_weights().unwrap().to_vec();
        let mut same = field.clone();
        let settings = TerrainNoise::default();
        field.generate_noise(settings).unwrap();
        same.generate_noise(settings).unwrap();
        assert_eq!(field, same);
        assert_eq!(field.paint_weights().unwrap(), weights);
        assert!(field
            .heights()
            .iter()
            .all(|h| h.abs() <= settings.amplitude));
        assert!(field.heights().windows(2).any(|p| p[0] != p[1]));
        same.generate_noise(TerrainNoise {
            seed: 1,
            ..settings
        })
        .unwrap();
        assert_ne!(field.heights(), same.heights());
        let before = same.clone();
        assert!(same
            .generate_noise(TerrainNoise {
                octaves: 0,
                ..settings
            })
            .is_err());
        assert_eq!(same, before);
    }

    #[test]
    fn world_offset_noise_and_paint_reject_invalid_inputs_atomically() {
        let mut field = HeightField::flat(5, 5, 2., 0.).unwrap();
        field
            .generate_noise_at(TerrainNoise::default(), [1000., -2000.])
            .unwrap();
        field.set_paint_weights(vec![[0, 200, 55, 0]; 25]).unwrap();
        let before = field.clone();
        assert!(field
            .generate_noise_at(TerrainNoise::default(), [f64::NAN, 0.])
            .is_err());
        assert!(field.set_paint_weights(vec![[0, 0, 0, 0]; 25]).is_err());
        assert!(field.set_paint_weights(vec![[255, 0, 0, 0]; 24]).is_err());
        assert_eq!(field, before);
    }
}
