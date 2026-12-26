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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightGridStats {
    pub cells: usize,
    pub occupied_cells: usize,
    pub light_references: usize,
    pub max_lights_per_cell: usize,
}

/// Four RGBA texels in the order used by clustered light buffer uploads.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClusterLightRecord {
    pub position_radius: [f32; 4],
    pub color_intensity: [f32; 4],
    pub direction: [f32; 4],
    pub cone_cosines: [f32; 4],
}

fn point_record(p: PointLight) -> ClusterLightRecord {
    ClusterLightRecord {
        position_radius: [p.position[0], p.position[1], p.position[2], p.radius],
        color_intensity: [p.color[0], p.color[1], p.color[2], p.intensity],
        ..Default::default()
    }
}

fn spot_record(s: SpotLight) -> ClusterLightRecord {
    ClusterLightRecord {
        direction: [s.direction[0], s.direction[1], s.direction[2], 0.],
        cone_cosines: [
            s.inner_angle.to_radians().cos(),
            s.outer_angle.to_radians().cos(),
            0.,
            0.,
        ],
        ..point_record(s.point)
    }
}

/// A matched grid and light table. Encoded indices address the corresponding
/// point or spot table. Rebuild together when light positions or ordering change.
#[derive(Debug)]
pub struct ClusteredLightFrame {
    layout: LightGridLayout,
    clusters: PackedLightClusters,
    points: Vec<ClusterLightRecord>,
    spots: Vec<ClusterLightRecord>,
}

impl ClusteredLightFrame {
    /// Bound the GPU payload while constructing the CPU grid. The budget
    /// includes offsets, indices and padded light records.
    pub fn build_with_budget(
        origin: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
        points: &[PointLight],
        spots: &[SpotLight],
        byte_budget: usize,
    ) -> Result<Self, String> {
        let cells = dimensions
            .iter()
            .try_fold(1usize, |a, &b| a.checked_mul(b))
            .filter(|&n| n > 0 && n <= 1_000_000)
            .ok_or("Invalid light grid dimensions")?;
        if points.len() > 4096 || spots.len() > 4096 {
            return Err("Too many clustered lights".into());
        }
        let fixed_bytes =
            (cells + 1) * 4 + (points.len() * 64).max(16) + (spots.len() * 64).max(16);
        let reference_bytes = byte_budget
            .checked_sub(fixed_bytes)
            .filter(|&n| n >= 4)
            .ok_or("Cluster light payload exceeds budget before grid construction")?;
        let grid = LightClusters::build_with_reference_limit(
            origin,
            cell_size,
            dimensions,
            points,
            spots,
            (reference_bytes / 4).min(8_000_000),
        )?;
        Ok(Self::from_grid(grid, points, spots))
    }

    /// Build a camera-centered snapshot using a cell-aligned world origin.
    pub fn around(
        camera: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<Self, String> {
        let layout = LightGridLayout::around(camera, cell_size, dimensions)?;
        Self::build(
            layout.origin,
            layout.cell_size,
            layout.dimensions,
            points,
            spots,
        )
    }

    pub fn build(
        origin: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<Self, String> {
        let grid = LightClusters::build(origin, cell_size, dimensions, points, spots)?;
        Ok(Self::from_grid(grid, points, spots))
    }

    fn from_grid(grid: LightClusters, points: &[PointLight], spots: &[SpotLight]) -> Self {
        let points = points.iter().copied().map(point_record).collect();
        let spots = spots.iter().copied().map(spot_record).collect();
        Self {
            layout: grid.layout(),
            clusters: grid.pack(),
            points,
            spots,
        }
    }

    /// The caller must verify that light geometry and active status are unchanged.
    pub(crate) fn refresh_records(
        &mut self,
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<(), String> {
        if points.len() != self.points.len() || spots.len() != self.spots.len() {
            return Err("Light table sizes changed".into());
        }
        for p in points {
            p.validate()?;
        }
        for s in spots {
            s.validate()?;
        }
        self.points
            .iter_mut()
            .zip(points)
            .for_each(|(out, p)| *out = point_record(*p));
        self.spots
            .iter_mut()
            .zip(spots)
            .for_each(|(out, s)| *out = spot_record(*s));
        Ok(())
    }

    pub fn layout(&self) -> LightGridLayout {
        self.layout
    }
    pub fn clusters(&self) -> &PackedLightClusters {
        &self.clusters
    }
    pub fn points(&self) -> &[ClusterLightRecord] {
        &self.points
    }
    pub fn spots(&self) -> &[ClusterLightRecord] {
        &self.spots
    }

    /// Summarize grid density for diagnostics and cell-size tuning.
    pub fn stats(&self) -> LightGridStats {
        let mut stats = LightGridStats {
            cells: self.clusters.offsets.len().saturating_sub(1),
            light_references: self.clusters.indices.len(),
            ..Default::default()
        };
        for pair in self.clusters.offsets.windows(2) {
            let count = (pair[1] - pair[0]) as usize;
            stats.occupied_cells += usize::from(count > 0);
            stats.max_lights_per_cell = stats.max_lights_per_cell.max(count);
        }
        stats
    }

    /// Return the conservative candidate records for a world-space point.
    pub fn candidates(
        &self,
        position: [f32; 3],
    ) -> Option<impl Iterator<Item = (ClusterLight, &ClusterLightRecord)>> {
        let cell = self.clusters.cell(self.layout.cell_index(position)?)?;
        Some(
            cell.iter()
                .copied()
                .map(PackedLightClusters::decode_light)
                .filter_map(|key| {
                    let record = match key {
                        ClusterLight::Point(i) => self.points.get(i),
                        ClusterLight::Spot(i) => self.spots.get(i),
                    }?;
                    Some((key, record))
                }),
        )
    }
}

/// World-space coordinates shared by CPU queries and a future GPU grid upload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightGridLayout {
    pub origin: [f32; 3],
    pub cell_size: f32,
    pub dimensions: [usize; 3],
}

impl LightGridLayout {
    /// Center a grid on the camera's world-space cell. The origin stays fixed
    /// until the camera crosses a cell boundary. Rebase very large coordinates
    /// before calling when adjacent cells cannot be represented in f32.
    pub fn around(
        camera: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
    ) -> Result<Self, String> {
        let count = dimensions.iter().try_fold(1usize, |a, &b| a.checked_mul(b));
        if !camera.iter().all(|v| v.is_finite())
            || !cell_size.is_finite()
            || cell_size <= 0.
            || !matches!(count, Some(1..=1_000_000))
        {
            return Err("Invalid camera light grid settings".into());
        }
        let mut origin = [0.; 3];
        for i in 0..3 {
            let size = f64::from(cell_size);
            let start = ((f64::from(camera[i]) / size).floor() - (dimensions[i] / 2) as f64) * size;
            let end = start + dimensions[i] as f64 * size;
            origin[i] = start as f32;
            let end_f32 = end as f32;
            if !origin[i].is_finite()
                || !end_f32.is_finite()
                || (f64::from(origin[i]) - start).abs() > size * 0.0001
                || origin[i] + cell_size == origin[i]
                || end_f32 - cell_size == end_f32
            {
                return Err(
                    "Light grid cells exceed world-coordinate precision; rebase the origin".into(),
                );
            }
        }
        Ok(Self {
            origin,
            cell_size,
            dimensions,
        })
    }

    /// Return the x-major cell index, or None outside the grid.
    pub fn cell_index(self, position: [f32; 3]) -> Option<usize> {
        if !self.cell_size.is_finite() || self.cell_size <= 0. {
            return None;
        }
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
        coord[2]
            .checked_mul(self.dimensions[1])?
            .checked_add(coord[1])?
            .checked_mul(self.dimensions[0])?
            .checked_add(coord[0])
    }
}

impl PackedLightClusters {
    /// Read a cell's encoded light indices, rejecting malformed offsets.
    pub fn cell(&self, index: usize) -> Option<&[u32]> {
        let start = *self.offsets.get(index)? as usize;
        let end = *self.offsets.get(index.checked_add(1)?)? as usize;
        self.indices.get(start..end)
    }

    pub fn decode_light(encoded: u32) -> ClusterLight {
        let index = (encoded & !(1 << 31)) as usize;
        if encoded & (1 << 31) == 0 {
            ClusterLight::Point(index)
        } else {
            ClusterLight::Spot(index)
        }
    }
}

/// Conservative world-space light lists for a bounded grid.
pub struct LightClusters {
    origin: [f32; 3],
    cell_size: f32,
    dimensions: [usize; 3],
    cells: Vec<Vec<ClusterLight>>,
}

impl LightClusters {
    pub fn layout(&self) -> LightGridLayout {
        LightGridLayout {
            origin: self.origin,
            cell_size: self.cell_size,
            dimensions: self.dimensions,
        }
    }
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
        Self::build_with_reference_limit(origin, cell_size, dimensions, points, spots, 8_000_000)
    }

    fn build_with_reference_limit(
        origin: [f32; 3],
        cell_size: f32,
        dimensions: [usize; 3],
        points: &[PointLight],
        spots: &[SpotLight],
        reference_limit: usize,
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
            let cone = match key {
                ClusterLight::Point(_) => None,
                ClusterLight::Spot(i) => Some(SpotCellCone::new(spots[i], cell_size)),
            };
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
                        if distance2 <= f64::from(light.radius).powi(2)
                            && cone
                                .as_ref()
                                .is_none_or(|cone| cone.may_intersect(origin, cell_size, coord))
                        {
                            refs += 1;
                            if refs > reference_limit {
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
        self.cells
            .get(self.layout().cell_index(position)?)
            .map(Vec::as_slice)
    }
}

/// Bound the cell by a sphere and compare its angular radius with the cone.
/// Precompute the cone terms once per light, avoiding trigonometry per cell.
struct SpotCellCone {
    position: [f64; 3],
    direction: [f64; 3],
    sine: f64,
    cosine: f64,
    cell_radius: f64,
}

impl SpotCellCone {
    fn new(spot: SpotLight, cell_size: f32) -> Self {
        let direction = spot.direction.map(f64::from);
        let length = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
        let (sine, cosine) = f64::from(spot.outer_angle).to_radians().sin_cos();
        Self {
            position: spot.point.position.map(f64::from),
            direction: direction.map(|v| v / length),
            sine,
            cosine,
            cell_radius: 3_f64.sqrt() * f64::from(cell_size) * 0.5,
        }
    }

    fn may_intersect(&self, origin: [f32; 3], cell_size: f32, coord: [usize; 3]) -> bool {
        let half = f64::from(cell_size) * 0.5;
        let delta: [f64; 3] = std::array::from_fn(|i| {
            f64::from(origin[i]) + (2. * coord[i] as f64 + 1.) * half - self.position[i]
        });
        let distance = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
        if distance <= self.cell_radius {
            return true;
        }
        let sin_radius = (self.cell_radius / distance).clamp(0., 1.);
        let cos_radius = (1. - sin_radius * sin_radius).max(0.).sqrt();
        let threshold = self.cosine * cos_radius - self.sine * sin_radius;
        let cosine = (0..3).map(|i| delta[i] * self.direction[i]).sum::<f64>() / distance;
        cosine + 1e-12 >= threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "synthetic CPU benchmark"]
    fn benchmark_cluster_rebuild_and_shading_refresh() {
        use std::{hint::black_box, time::Instant};
        let points: Vec<_> = (0..256)
            .map(|i| PointLight {
                position: [(i % 16) as f32 * 3. - 24., 1., (i / 16) as f32 * 3. - 24.],
                radius: 6.,
                ..Default::default()
            })
            .collect();
        let spots: Vec<_> = points
            .iter()
            .take(64)
            .map(|&point| SpotLight {
                point,
                ..Default::default()
            })
            .collect();
        let mut frame =
            ClusteredLightFrame::build([-32., -8., -32.], 4., [16, 4, 16], &points, &spots)
                .unwrap();
        let mut rebuild = Vec::new();
        let mut refresh = Vec::new();
        for _ in 0..15 {
            let start = Instant::now();
            black_box(
                ClusteredLightFrame::build(
                    [-32., -8., -32.],
                    4.,
                    [16, 4, 16],
                    black_box(&points),
                    black_box(&spots),
                )
                .unwrap(),
            );
            rebuild.push(start.elapsed());
            let start = Instant::now();
            frame
                .refresh_records(black_box(&points), black_box(&spots))
                .unwrap();
            black_box(frame.points());
            refresh.push(start.elapsed());
        }
        rebuild.sort_unstable();
        refresh.sort_unstable();
        eprintln!(
            "cluster CPU median rebuild {:?}, record refresh {:?}, grid {:?}",
            rebuild[7],
            refresh[7],
            frame.stats()
        );
    }

    #[test]
    fn grid_stats_report_occupancy_and_reference_density() {
        let point = PointLight {
            position: [0.5; 3],
            radius: 0.4,
            ..Default::default()
        };
        let other = PointLight {
            position: [1.5, 0.5, 0.5],
            ..point
        };
        let frame = ClusteredLightFrame::build([0.; 3], 1., [3, 1, 1], &[point, point, other], &[])
            .unwrap();
        assert_eq!(
            frame.stats(),
            LightGridStats {
                cells: 3,
                occupied_cells: 2,
                light_references: 3,
                max_lights_per_cell: 2
            }
        );
    }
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
        assert_eq!(
            packed
                .cell(0)
                .unwrap()
                .iter()
                .copied()
                .map(PackedLightClusters::decode_light)
                .collect::<Vec<_>>(),
            [ClusterLight::Point(0), ClusterLight::Spot(0)]
        );
        assert_eq!(packed.cell(1), Some(&[][..]));
        assert!(packed.cell(2).is_none());
        assert_eq!(grid.layout().cell_index([1.5, 0.5, 0.5]), Some(1));
        assert!(grid.layout().cell_index([2., 0., 0.]).is_none());
    }

    #[test]
    fn spot_cones_exclude_cells_behind_and_beside_the_light() {
        let spot = SpotLight {
            point: PointLight {
                position: [0.; 3],
                radius: 9.,
                ..Default::default()
            },
            direction: [1., 0., 0.],
            inner_angle: 5.,
            outer_angle: 10.,
        };
        let grid = LightClusters::build([-10.; 3], 1., [20; 3], &[], &[spot]).unwrap();
        assert!(grid
            .at([5.5, 0.5, 0.5])
            .unwrap()
            .contains(&ClusterLight::Spot(0)));
        assert!(grid.at([-5.5, 0.5, 0.5]).unwrap().is_empty());
        assert!(grid.at([0.5, 5.5, 0.5]).unwrap().is_empty());
        assert!(grid
            .at([0., 0., 0.])
            .unwrap()
            .contains(&ClusterLight::Spot(0)));
    }

    #[test]
    fn spot_grid_retains_sampled_illuminated_points() {
        let spot = SpotLight {
            point: PointLight {
                position: [-1.3, 0.2, 1.1],
                radius: 6.,
                ..Default::default()
            },
            direction: [0.6, 0.8, 0.],
            inner_angle: 12.,
            outer_angle: 32.,
        };
        let grid = LightClusters::build([-8.; 3], 0.5, [32; 3], &[], &[spot]).unwrap();
        let mut hits = 0;
        let mut seed = 12345u32;
        for _ in 0..50_000 {
            let p: [f32; 3] = std::array::from_fn(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed as f64 / u32::MAX as f64 * 16. - 8.) as f32
            });
            let d: [f32; 3] = std::array::from_fn(|i| p[i] - spot.point.position[i]);
            let distance = d.iter().map(|v| v * v).sum::<f32>().sqrt();
            let dot = d[0] * 0.6 + d[1] * 0.8;
            if distance > 0.
                && distance < spot.point.radius
                && dot / distance > spot.outer_angle.to_radians().cos()
            {
                hits += 1;
                assert!(
                    grid.at(p).unwrap().contains(&ClusterLight::Spot(0)),
                    "{p:?}"
                );
            }
        }
        assert!(hits > 100);
    }

    #[test]
    fn malformed_packed_ranges_are_rejected() {
        let packed = PackedLightClusters {
            offsets: vec![2, 1, 9],
            indices: vec![0, 1],
        };
        assert!(packed.cell(0).is_none());
        assert!(packed.cell(1).is_none());
        assert!(packed.cell(usize::MAX).is_none());
        let layout = LightGridLayout {
            origin: [0.; 3],
            cell_size: 0.,
            dimensions: [1; 3],
        };
        assert!(layout.cell_index([0.; 3]).is_none());
    }

    #[test]
    fn clustered_frame_keeps_gpu_records_aligned_with_indices() {
        let points = vec![
            PointLight {
                position: [0.5; 3],
                radius: 0.4,
                ..Default::default()
            };
            7
        ];
        let spot = SpotLight {
            point: points[0],
            direction: [1., 0., 0.],
            ..Default::default()
        };
        let frame = ClusteredLightFrame::build([0.; 3], 1., [2, 1, 1], &points, &[spot]).unwrap();
        assert_eq!(std::mem::size_of::<ClusterLightRecord>(), 64);
        assert_eq!(frame.points().len(), 7);
        assert_eq!(frame.spots()[0].direction, [1., 0., 0., 0.]);
        assert!(frame.spots()[0].cone_cosines[0] > frame.spots()[0].cone_cosines[1]);
        let candidates: Vec<_> = frame.candidates([0.5; 3]).unwrap().collect();
        assert_eq!(candidates.len(), 8);
        assert_eq!(candidates[6].0, ClusterLight::Point(6));
        assert_eq!(candidates[7].0, ClusterLight::Spot(0));
        assert_eq!(candidates[7].1.position_radius, [0.5, 0.5, 0.5, 0.4]);
        assert_eq!(frame.candidates([1.5, 0.5, 0.5]).unwrap().count(), 0);
        assert!(frame.candidates([f32::NAN; 3]).is_none());
    }

    #[test]
    fn camera_grid_moves_only_when_crossing_cell_boundaries() {
        let a = LightGridLayout::around([-0.1, 2.1, 5.9], 2., [4, 3, 2]).unwrap();
        let b = LightGridLayout::around([-1.9, 3.9, 4.1], 2., [4, 3, 2]).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.origin, [-6., 0., 2.]);
        let c = LightGridLayout::around([0., 2.1, 5.9], 2., [4, 3, 2]).unwrap();
        assert_eq!(c.origin, [-4., 0., 2.]);
        let frame = ClusteredLightFrame::around([-0.1, 2.1, 5.9], 2., [4, 3, 2], &[], &[]).unwrap();
        assert_eq!(frame.layout(), a);
        assert!(frame.candidates([-0.1, 2.1, 5.9]).unwrap().next().is_none());
    }

    #[test]
    fn camera_grid_rejects_invalid_or_unrepresentable_layouts() {
        assert!(LightGridLayout::around([f32::NAN; 3], 1., [1; 3]).is_err());
        assert!(LightGridLayout::around([0.; 3], 0., [1; 3]).is_err());
        assert!(LightGridLayout::around([0.; 3], 1., [0, 1, 1]).is_err());
        assert!(LightGridLayout::around([0.; 3], 1., [usize::MAX, 2, 2]).is_err());
        assert!(LightGridLayout::around([100_000_000.; 3], 0.01, [2; 3]).is_err());
    }

    #[test]
    fn refresh_records_validates_before_changing_any_table() {
        let point = PointLight::default();
        let spot = SpotLight::default();
        let mut frame = ClusteredLightFrame::build([0.; 3], 1., [2; 3], &[point], &[spot]).unwrap();
        let before = frame.points()[0];
        let brighter = PointLight {
            intensity: 30.,
            ..point
        };
        let invalid = SpotLight {
            outer_angle: 0.,
            ..spot
        };
        assert!(frame.refresh_records(&[brighter], &[invalid]).is_err());
        assert_eq!(frame.points()[0], before);
        frame.refresh_records(&[brighter], &[spot]).unwrap();
        assert_eq!(frame.points()[0].color_intensity[3], 30.);
        assert!(frame.refresh_records(&[], &[spot]).is_err());
    }

    #[test]
    fn payload_budget_limits_grid_references_before_packing() {
        let point = PointLight {
            position: [0.5; 3],
            radius: 0.4,
            ..Default::default()
        };
        let build = |budget| {
            ClusteredLightFrame::build_with_budget([0.; 3], 1., [2, 1, 1], &[point], &[], budget)
        };
        assert!(build(91).is_err());
        assert!(build(95).is_err());
        let frame = build(96).unwrap();
        assert_eq!(frame.clusters().indices.len(), 1);
        assert!(ClusteredLightFrame::build_with_budget([0.; 3], 1., [1; 3], &[], &[], 43).is_err());
        assert!(ClusteredLightFrame::build_with_budget([0.; 3], 1., [1; 3], &[], &[], 44).is_ok());
        assert!(ClusteredLightFrame::build_with_budget(
            [0.; 3],
            1.,
            [usize::MAX, 2, 1],
            &[],
            &[],
            usize::MAX
        )
        .is_err());
    }
}
