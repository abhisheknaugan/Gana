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

/// Settings for mass-conserving thermal erosion on a heightfield.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThermalErosionSettings {
    pub iterations: u32,
    /// Maximum stable slope in degrees.
    pub talus_degrees: f32,
    /// Fraction of the stable transfer rate applied on each iteration.
    pub strength: f32,
}

impl Default for ThermalErosionSettings {
    fn default() -> Self {
        Self {
            iterations: 24,
            talus_degrees: 32.,
            strength: 0.8,
        }
    }
}

impl ThermalErosionSettings {
    pub(super) fn validate(self) -> Result<(), String> {
        if self.iterations == 0
            || !(0. ..=89.).contains(&self.talus_degrees)
            || !(0. ..=1.).contains(&self.strength)
        {
            return Err("Invalid thermal erosion settings".into());
        }
        Ok(())
    }
}

pub(super) const THERMAL_NEIGHBORS: [(i64, i64); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThermalErosionReport {
    pub iterations: u32,
    pub changed_samples: usize,
    /// Sum of transferred height times cell area, including repeated transfers.
    pub transported_volume: f64,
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
    /// Relax slopes above the talus angle using simultaneous, downhill transfers.
    /// The outer sample ring stays fixed so adjacent terrain tiles can retain
    /// their shared boundary. Paint and material layers are preserved.
    pub fn erode_thermal(
        &mut self,
        settings: ThermalErosionSettings,
    ) -> Result<ThermalErosionReport, String> {
        settings.validate()?;
        let count = self.heights.len();
        let mut heights = Vec::new();
        heights
            .try_reserve_exact(count)
            .map_err(|_| "Insufficient erosion memory")?;
        heights.extend(self.heights.iter().map(|&h| f64::from(h)));
        let mut delta = Vec::new();
        delta
            .try_reserve_exact(count)
            .map_err(|_| "Insufficient erosion memory")?;
        delta.resize(count, 0f64);
        let slope = f64::from(settings.talus_degrees).to_radians().tan();
        let spacing = f64::from(self.spacing);
        let mut report = ThermalErosionReport::default();
        for _ in 0..settings.iterations {
            delta.fill(0.);
            let mut moved = 0.;
            // Exclude the outer ring as both donors and receivers.
            for z in 1..self.depth.saturating_sub(1) {
                for x in 1..self.width.saturating_sub(1) {
                    let i = z * self.width + x;
                    let mut best = 0.;
                    let mut destination = i;
                    for (dx, dz) in THERMAL_NEIGHBORS {
                        let nx = x as i64 + dx;
                        let nz = z as i64 + dz;
                        if nx <= 0
                            || nz <= 0
                            || nx >= self.width as i64 - 1
                            || nz >= self.depth as i64 - 1
                        {
                            continue;
                        }
                        let j = nz as usize * self.width + nx as usize;
                        let distance = if dx != 0 && dz != 0 {
                            spacing * std::f64::consts::SQRT_2
                        } else {
                            spacing
                        };
                        let excess = heights[i] - heights[j] - slope * distance;
                        if excess > best {
                            best = excess;
                            destination = j;
                        }
                    }
                    if best > 0. {
                        // Eight possible incoming neighbors bound the total
                        // transfer rate, keeping updates stable.
                        let amount = best * f64::from(settings.strength) * 0.125;
                        delta[i] -= amount;
                        delta[destination] += amount;
                        moved += amount;
                    }
                }
            }
            report.iterations += 1;
            report.transported_volume += moved * spacing * spacing;
            if moved == 0. {
                break;
            }
            for (height, change) in heights.iter_mut().zip(&delta) {
                *height += change;
            }
        }
        let result: Vec<f32> = heights.into_iter().map(|h| h as f32).collect();
        if result.iter().any(|h| !h.is_finite() || h.abs() > 10000.) {
            return Err("Erosion produced invalid heights".into());
        }
        report.changed_samples = result
            .iter()
            .zip(self.heights.iter())
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        if report.changed_samples > 0 {
            self.heights = result.into();
        }
        Ok(report)
    }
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
    fn thermal_erosion_preserves_mass_borders_and_paint() {
        let mut heights = vec![0.; 81];
        heights[4 * 9 + 4] = 20.;
        let mut field = HeightField::new(9, 9, 1., heights).unwrap();
        field.paint([0., 0.], 3., 1., 2).unwrap();
        let before = field.clone();
        let mut repeat = field.clone();
        let report = field.erode_thermal(Default::default()).unwrap();
        assert_eq!(report, repeat.erode_thermal(Default::default()).unwrap());
        assert_eq!(field, repeat);
        assert!(report.changed_samples > 1 && report.transported_volume > 0.);
        assert!(field.heights()[40] < before.heights()[40]);
        assert_eq!(field.paint_weights(), before.paint_weights());
        for z in 0..9 {
            for x in 0..9 {
                if x == 0 || z == 0 || x == 8 || z == 8 {
                    assert_eq!(field.heights()[z * 9 + x], before.heights()[z * 9 + x]);
                }
            }
        }
        let sum = |f: &HeightField| f.heights().iter().map(|&h| f64::from(h)).sum::<f64>();
        assert!((sum(&field) - sum(&before)).abs() < 0.00001);
    }

    #[test]
    fn thermal_erosion_rejects_invalid_settings_atomically() {
        let mut field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let before = field.clone();
        for settings in [
            ThermalErosionSettings {
                iterations: 0,
                ..Default::default()
            },
            ThermalErosionSettings {
                talus_degrees: f32::NAN,
                ..Default::default()
            },
            ThermalErosionSettings {
                strength: 1.1,
                ..Default::default()
            },
        ] {
            assert!(field.erode_thermal(settings).is_err());
            assert_eq!(field, before);
        }
        let report = field.erode_thermal(Default::default()).unwrap();
        assert_eq!(report.changed_samples, 0);
        assert_eq!(report.iterations, 1);
        assert_eq!(field, before);
    }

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
