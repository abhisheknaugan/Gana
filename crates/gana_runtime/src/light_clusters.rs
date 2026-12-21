use gana_core::{PointLight, SpotLight};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClusterLight {
    Point(usize),
    Spot(usize),
}

/// Compact light lists in x-major cell order. The high bit identifies a spot light.
#[derive(Debug, PartialEq, Eq)]
pub struct PackedLightClusters {
    /// One offset per cell plus a final end offset.
    pub offsets: Vec<u32>,
    pub indices: Vec<u32>,
}

/// Conservative world-space light lists for a bounded grid. Spots use their range sphere.
pub struct LightClusters {
    origin: [f32; 3],
    cell_size: f32,
    dimensions: [usize; 3],
    cells: Vec<Vec<ClusterLight>>,
}

impl LightClusters {
    /// Produce contiguous buffers suitable for upload alongside the light arrays.
    pub fn pack(&self) -> PackedLightClusters {
        let mut offsets = Vec::with_capacity(self.cells.len() + 1);
        let mut indices = Vec::new();
        for cell in &self.cells {
            // Construction limits the total reference count to eight million.
            offsets.push(indices.len() as u32);
            indices.extend(cell.iter().map(|light| match *light {
                ClusterLight::Point(i) => i as u32,
                ClusterLight::Spot(i) => (i as u32) | (1 << 31),
            }));
        }
        offsets.push(indices.len() as u32);
        PackedLightClusters { offsets, indices }
    }

    pub fn build(
        origin: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<Self, String> {
        let count = dimensions
            .iter()
            .try_fold(1usize, |a, &b| a.checked_mul(b))
            .filter(|&n| n > 0 && n <= 1_000_000)
            .ok_or("Invalid light grid dimensions")?;
        if !origin.iter().all(|v| v.is_finite())
            || !cell_size.is_finite()
            || cell_size <= 0.
            || (0..3).any(|i| !(origin[i] + cell_size * dimensions[i] as f32).is_finite())
            || points.len() > 4096
            || spots.len() > 4096
        {
            return Err("Invalid light grid settings".into());
        }
        for spot in spots {
            spot.validate()?;
        }
        let mut grid = Self {
            origin,
            cell_size,
            dimensions,
            cells: vec![Vec::new(); count],
        };
        let mut refs = 0usize;
        for (key, light) in points
            .iter()
            .copied()
            .enumerate()
            .map(|(i, l)| (ClusterLight::Point(i), l))
            .chain(
                spots
                    .iter()
                    .copied()
                    .enumerate()
                    .map(|(i, l)| (ClusterLight::Spot(i), l.point)),
            )
        {
            light.validate()?;
            if light.intensity == 0. {
                continue;
            }
            let mut lo = [0; 3];
            let mut hi = [0; 3];
            let mut outside = false;
            for i in 0..3 {
                let a = ((f64::from(light.position[i])
                    - f64::from(light.radius)
                    - f64::from(origin[i]))
                    / f64::from(cell_size))
                .floor();
                let b = ((f64::from(light.position[i]) + f64::from(light.radius)
                    - f64::from(origin[i]))
                    / f64::from(cell_size))
                .floor();
                if b < 0. || a >= dimensions[i] as f64 {
                    outside = true;
                    break;
                }
                lo[i] = a.max(0.) as usize;
                hi[i] = (b.max(0.) as usize).min(dimensions[i] - 1);
            }
            if outside {
                continue;
            }
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let coord = [x, y, z];
                        let distance2: f64 = (0..3)
                            .map(|i| {
                                let min =
                                    f64::from(origin[i]) + coord[i] as f64 * f64::from(cell_size);
                                let max = min + f64::from(cell_size);
                                let p = f64::from(light.position[i]);
                                (p - p.clamp(min, max)).powi(2)
                            })
                            .sum();
                        if distance2 <= f64::from(light.radius).powi(2) {
                            refs += 1;
                            if refs > 8_000_000 {
                                return Err("Light grid reference budget exceeded".into());
                            }
                            let index = grid.index(coord);
                            grid.cells[index].push(key);
                        }
                    }
                }
            }
        }
        Ok(grid)
    }

    fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        (z * self.dimensions[1] + y) * self.dimensions[0] + x
    }

    /// Return the light list for a point inside the grid.
    pub fn at(&self, position: [f32; 3]) -> Option<&[ClusterLight]> {
        let mut coord = [0; 3];
        for i in 0..3 {
            let v = ((f64::from(position[i]) - f64::from(self.origin[i]))
                / f64::from(self.cell_size))
            .floor();
            if !v.is_finite() || v < 0. || v >= self.dimensions[i] as f64 {
                return None;
            }
            coord[i] = v as usize;
        }
        Some(&self.cells[self.index(coord)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assigns_intersecting_lights_and_rejects_outside_queries() {
        let point = PointLight {
            position: [0.5; 3],
            radius: 0.4,
            ..Default::default()
        };
        let spot = SpotLight {
            point: PointLight {
                position: [2.5; 3],
                ..point
            },
            ..Default::default()
        };
        let grid = LightClusters::build([0.; 3], 1., [3; 3], &[point], &[spot]).unwrap();
        assert_eq!(grid.at([0.5; 3]).unwrap(), &[ClusterLight::Point(0)]);
        assert_eq!(grid.at([2.5; 3]).unwrap(), &[ClusterLight::Spot(0)]);
        assert!(grid.at([3.; 3]).is_none());
        assert!(grid.at([f32::NAN; 3]).is_none());
        assert!(LightClusters::build([0.; 3], 0., [1; 3], &[], &[]).is_err());
    }

    #[test]
    fn packed_lists_preserve_cell_order_and_light_types() {
        let point = PointLight {
            position: [0.5; 3],
            radius: 0.4,
            ..Default::default()
        };
        let spot = SpotLight {
            point,
            ..Default::default()
        };
        let grid = LightClusters::build([0.; 3], 1., [2, 1, 1], &[point], &[spot]).unwrap();
        let packed = grid.pack();
        assert_eq!(packed.offsets, [0, 2, 2]);
        assert_eq!(packed.indices, [0, 1 << 31]);
    }
}
