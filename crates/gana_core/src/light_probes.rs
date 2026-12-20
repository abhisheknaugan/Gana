//! Diffuse irradiance probes using second-order spherical harmonics.
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightProbe {
    coefficients: [[f32; 3]; 9],
}

fn basis(direction: [f32; 3]) -> Option<[f32; 9]> {
    let len = direction.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !len.is_finite() || len < 1e-10 {
        return None;
    }
    let [x, y, z] = direction.map(|v| v / len);
    Some([
        0.282095,
        0.488603 * y,
        0.488603 * z,
        0.488603 * x,
        1.092548 * x * y,
        1.092548 * y * z,
        0.315392 * (3.0 * z * z - 1.0),
        1.092548 * x * z,
        0.546274 * (x * x - y * y),
    ])
}

impl LightProbe {
    /// Project linear radiance samples with solid angle weights into nine coefficients.
    pub fn from_samples(samples: &[([f32; 3], [f32; 3], f32)]) -> Option<Self> {
        let mut coefficients = [[0.0; 3]; 9];
        let mut weight_sum = 0.0;
        for &(direction, radiance, weight) in samples {
            let b = basis(direction)?;
            if !weight.is_finite()
                || weight <= 0.0
                || radiance.iter().any(|v| !v.is_finite() || *v < 0.0)
            {
                return None;
            }
            weight_sum += weight;
            for i in 0..9 {
                for (channel, value) in radiance.iter().enumerate() {
                    coefficients[i][channel] += b[i] * value * weight;
                }
            }
        }
        if !weight_sum.is_finite() || weight_sum <= 0.0 {
            return None;
        }
        // Normalize arbitrary quadrature weights to the full sphere.
        for c in coefficients.iter_mut().flatten() {
            *c *= 4.0 * PI / weight_sum;
        }
        coefficients
            .iter()
            .flatten()
            .all(|v| v.is_finite())
            .then_some(Self { coefficients })
    }

    /// Evaluate cosine-convolved diffuse irradiance in linear color space.
    pub fn irradiance(self, normal: [f32; 3]) -> Option<[f32; 3]> {
        let b = basis(normal)?;
        let mut result = [0.0; 3];
        for (i, value) in b.iter().enumerate() {
            let convolution = match i {
                0 => PI,
                1..=3 => 2.0 * PI / 3.0,
                _ => PI / 4.0,
            };
            for (channel, out) in result.iter_mut().enumerate() {
                *out += self.coefficients[i][channel] * value * convolution;
            }
        }
        Some(result.map(|v| v.max(0.0)))
    }

    fn blend(self, other: Self, t: f32) -> Self {
        Self {
            coefficients: std::array::from_fn(|i| {
                std::array::from_fn(|c| {
                    self.coefficients[i][c] * (1.0 - t) + other.coefficients[i][c] * t
                })
            }),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProbeGrid {
    origin: [f32; 3],
    spacing: [f32; 3],
    dimensions: [usize; 3],
    probes: Vec<LightProbe>,
}

impl ProbeGrid {
    pub fn new(
        origin: [f32; 3],
        spacing: [f32; 3],
        dimensions: [usize; 3],
        probes: Vec<LightProbe>,
    ) -> Option<Self> {
        let count = dimensions
            .into_iter()
            .try_fold(1usize, |n, x| n.checked_mul(x))?;
        if count == 0
            || count > 1_048_576
            || count != probes.len()
            || origin.iter().any(|v| !v.is_finite())
            || spacing.iter().any(|v| !v.is_finite() || *v <= 0.0)
        {
            return None;
        }
        Some(Self {
            origin,
            spacing,
            dimensions,
            probes,
        })
    }

    /// Clamp outside positions to the grid edge.
    pub fn sample(&self, position: [f32; 3]) -> Option<LightProbe> {
        if position.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let p: [f32; 3] = std::array::from_fn(|i| {
            ((position[i] - self.origin[i]) / self.spacing[i])
                .clamp(0.0, (self.dimensions[i] - 1) as f32)
        });
        let lo = p.map(|v| v.floor() as usize);
        let hi: [usize; 3] = std::array::from_fn(|i| (lo[i] + 1).min(self.dimensions[i] - 1));
        let t: [f32; 3] = std::array::from_fn(|i| p[i] - lo[i] as f32);
        let at = |x: usize, y: usize, z: usize| {
            self.probes[(z * self.dimensions[1] + y) * self.dimensions[0] + x]
        };
        let row = |y, z| at(lo[0], y, z).blend(at(hi[0], y, z), t[0]);
        let plane = |z| row(lo[1], z).blend(row(hi[1], z), t[1]);
        Some(plane(lo[2]).blend(plane(hi[2]), t[2]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uniform(color: [f32; 3]) -> LightProbe {
        let directions = [
            [1., 0., 0.],
            [-1., 0., 0.],
            [0., 1., 0.],
            [0., -1., 0.],
            [0., 0., 1.],
            [0., 0., -1.],
        ];
        LightProbe::from_samples(&directions.map(|d| (d, color, 1.0))).unwrap()
    }

    #[test]
    fn uniform_radiance_has_pi_scaled_irradiance() {
        let p = uniform([0.5, 1.0, 2.0]);
        for n in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] {
            let e = p.irradiance(n).unwrap();
            for (value, color) in e.into_iter().zip([0.5, 1.0, 2.0]) {
                assert!((value - color * PI).abs() < 0.0001);
            }
        }
        assert!(p.irradiance([0.; 3]).is_none());
    }

    #[test]
    fn grid_interpolates_and_clamps() {
        let grid = ProbeGrid::new(
            [0.; 3],
            [2.; 3],
            [2, 1, 1],
            vec![uniform([0.; 3]), uniform([1.; 3])],
        )
        .unwrap();
        let middle = grid
            .sample([1., 0., 0.])
            .unwrap()
            .irradiance([0., 1., 0.])
            .unwrap();
        assert!((middle[0] - PI * 0.5).abs() < 0.0001);
        let edge = grid
            .sample([9., 0., 0.])
            .unwrap()
            .irradiance([0., 1., 0.])
            .unwrap();
        assert!((edge[0] - PI).abs() < 0.0001);
        assert!(grid.sample([f32::NAN, 0., 0.]).is_none());
    }
}
