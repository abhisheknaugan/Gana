//! Deterministic, chunk-independent vegetation placement on sampled terrain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VegetationRegion {
    /// Inclusive global grid coordinates.
    pub min: [i32; 2],
    /// Exclusive global grid coordinates.
    pub max: [i32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationSpecies {
    pub id: u32,
    pub weight: f64,
    pub scale: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationSettings {
    /// Minimum horizontal spacing in world units.
    pub spacing: f64,
    /// Fraction of candidate grid sites considered before spacing and terrain tests.
    pub density: f64,
    pub max_slope_degrees: f64,
    pub seed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationSurface {
    pub height: f64,
    pub normal: [f64; 3],
    /// Local density mask in the range zero to one.
    pub density: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationInstance {
    /// Stable global candidate coordinates.
    pub site: [i32; 2],
    pub species: u32,
    pub position: [f64; 3],
    pub yaw_degrees: f64,
    pub scale: f64,
}

/// Maximum sites in one scatter operation. Larger worlds can use more regions.
pub const MAX_VEGETATION_CANDIDATES: i64 = 1_000_000;

fn mix(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn hash(seed: u64, x: i64, z: i64, salt: u64) -> u64 {
    mix(seed ^ mix(x as u64) ^ mix((z as u64).wrapping_add(0x9e3779b97f4a7c15)) ^ salt)
}

fn unit(value: u64) -> f64 {
    (value >> 11) as f64 / 9_007_199_254_740_992.
}

fn site(settings: &VegetationSettings, x: i64, z: i64) -> Option<(f64, f64, u64)> {
    if unit(hash(settings.seed, x, z, 0)) >= settings.density {
        return None;
    }
    let px = (x as f64 + unit(hash(settings.seed, x, z, 1))) * settings.spacing;
    let pz = (z as f64 + unit(hash(settings.seed, x, z, 2))) * settings.spacing;
    Some((px, pz, hash(settings.seed, x, z, 3)))
}

type Site = Option<(f64, f64, u64)>;

// Five rolling rows cover the spacing neighborhood without retaining a whole region.
struct SiteRows {
    rows: [Vec<Site>; 5],
    first_x: i64,
    first_z: i64,
}

impl SiteRows {
    fn new(first_x: i64, first_z: i64, width: usize) -> Self {
        Self {
            rows: std::array::from_fn(|_| vec![None; width + 4]),
            first_x: first_x - 2,
            first_z,
        }
    }

    fn row_index(&self, z: i64) -> usize {
        (z - self.first_z + 2).rem_euclid(5) as usize
    }

    fn fill(&mut self, settings: &VegetationSettings, z: i64) {
        let index = self.row_index(z);
        for (offset, entry) in self.rows[index].iter_mut().enumerate() {
            *entry = site(settings, self.first_x + offset as i64, z);
        }
    }

    fn advance(&mut self, settings: &VegetationSettings, z: i64) {
        if z == self.first_z {
            for row in z - 2..=z + 2 {
                self.fill(settings, row);
            }
        } else {
            self.fill(settings, z + 2);
        }
    }

    fn get(&self, x: i64, z: i64) -> Site {
        self.rows[self.row_index(z)][(x - self.first_x) as usize]
    }
}

/// Generate placements for a region. Neighbor sites outside the region participate
/// in spacing checks, so adjacent regions produce the same result as a single region.
/// Surface sampling is called only for spacing winners. Rejected terrain can leave
/// empty space because neighboring sites compete before terrain sampling.
pub fn scatter_vegetation(
    settings: VegetationSettings,
    region: VegetationRegion,
    species: &[VegetationSpecies],
    mut surface: impl FnMut(f64, f64) -> Result<Option<VegetationSurface>, String>,
) -> Result<Vec<VegetationInstance>, String> {
    use std::collections::BTreeSet;
    if !settings.spacing.is_finite()
        || !(0.01..=10_000.).contains(&settings.spacing)
        || !settings.density.is_finite()
        || !(0. ..=1.).contains(&settings.density)
        || !settings.max_slope_degrees.is_finite()
        || !(0. ..=90.).contains(&settings.max_slope_degrees)
        || species.is_empty()
        || species.len() > 64
    {
        return Err("Invalid vegetation settings".into());
    }
    let mut ids = BTreeSet::new();
    let mut total_weight = 0.;
    for item in species {
        if item.id == 0
            || !ids.insert(item.id)
            || !item.weight.is_finite()
            || item.weight <= 0.
            || !item.scale.iter().all(|v| v.is_finite())
            || item.scale[0] <= 0.
            || item.scale[1] < item.scale[0]
        {
            return Err("Invalid vegetation species".into());
        }
        total_weight += item.weight;
    }
    if !total_weight.is_finite() {
        return Err("Vegetation weight overflow".into());
    }
    let width = i64::from(region.max[0]) - i64::from(region.min[0]);
    let depth = i64::from(region.max[1]) - i64::from(region.min[1]);
    if width < 0
        || depth < 0
        || width
            .checked_mul(depth)
            .is_none_or(|n| n > MAX_VEGETATION_CANDIDATES)
    {
        return Err("Invalid or excessive vegetation region".into());
    }
    if width == 0 || depth == 0 {
        return Ok(Vec::new());
    }
    let min_y = settings.max_slope_degrees.to_radians().cos();
    let mut result = Vec::new();
    // Extremely wide regions use direct sampling to keep scratch memory bounded.
    let mut rows = (width <= 8192).then(|| {
        SiteRows::new(
            i64::from(region.min[0]),
            i64::from(region.min[1]),
            width as usize,
        )
    });
    for z in i64::from(region.min[1])..i64::from(region.max[1]) {
        if let Some(rows) = &mut rows {
            rows.advance(&settings, z);
        }
        let sample = |x, z| {
            rows.as_ref()
                .map_or_else(|| site(&settings, x, z), |r| r.get(x, z))
        };
        for x in i64::from(region.min[0])..i64::from(region.max[0]) {
            let Some((px, pz, priority)) = sample(x, z) else {
                continue;
            };
            let mut wins = true;
            'neighbors: for nz in z - 2..=z + 2 {
                for nx in x - 2..=x + 2 {
                    if (nx, nz) == (x, z) {
                        continue;
                    }
                    if let Some((qx, qz, other)) = sample(nx, nz) {
                        if (other, nx, nz) > (priority, x, z)
                            && (px - qx).hypot(pz - qz) < settings.spacing
                        {
                            wins = false;
                            break 'neighbors;
                        }
                    }
                }
            }
            if !wins {
                continue;
            }
            let Some(hit) = surface(px, pz)? else {
                continue;
            };
            if !hit.height.is_finite()
                || !hit.normal.iter().all(|v| v.is_finite())
                || !hit.density.is_finite()
                || !(0. ..=1.).contains(&hit.density)
            {
                return Err("Invalid vegetation surface".into());
            }
            let length = hit.normal[0].hypot(hit.normal[1]).hypot(hit.normal[2]);
            if !length.is_finite() || length <= 0. {
                return Err("Invalid vegetation normal".into());
            }
            if hit.normal[1] / length + 1e-12 < min_y
                || unit(hash(settings.seed, x, z, 4)) >= hit.density
            {
                continue;
            }
            let mut choice = unit(hash(settings.seed, x, z, 5)) * total_weight;
            let mut selected = species.last().unwrap();
            for item in species {
                if choice < item.weight {
                    selected = item;
                    break;
                }
                choice -= item.weight;
            }
            let scale = selected.scale[0]
                + (selected.scale[1] - selected.scale[0]) * unit(hash(settings.seed, x, z, 6));
            result.push(VegetationInstance {
                site: [x as i32, z as i32],
                species: selected.id,
                position: [px, hit.height, pz],
                yaw_degrees: 360. * unit(hash(settings.seed, x, z, 7)),
                scale,
            });
        }
    }
    Ok(result)
}

/// Distance-based density reduction with stable per-site selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VegetationLod {
    near: f64,
    sparse: f64,
    end: f64,
    sparse_density: f64,
    seed: u64,
}

impl VegetationLod {
    pub fn new(
        near: f64,
        sparse: f64,
        end: f64,
        sparse_density: f64,
        seed: u64,
    ) -> Result<Self, String> {
        if ![near, sparse, end, sparse_density]
            .iter()
            .all(|v| v.is_finite())
            || near < 0.
            || sparse <= near
            || end <= sparse
            || !(0. ..=1.).contains(&sparse_density)
        {
            return Err("Invalid vegetation detail distances".into());
        }
        Ok(Self {
            near,
            sparse,
            end,
            sparse_density,
            seed,
        })
    }

    pub fn parameters(&self) -> ([f64; 3], f64, u64) {
        (
            [self.near, self.sparse, self.end],
            self.sparse_density,
            self.seed,
        )
    }

    pub fn max_distance(&self) -> f64 {
        self.end
    }

    /// Return the stable retention probability for the closest observer.
    pub fn density_at(&self, position: [f64; 2], observers: &[[f64; 2]]) -> Result<f64, String> {
        if observers.is_empty()
            || !position
                .iter()
                .chain(observers.iter().flatten())
                .all(|v| v.is_finite())
        {
            return Err("Invalid vegetation observers".into());
        }
        Ok(self.density_unchecked(position, observers))
    }

    fn density_unchecked(&self, position: [f64; 2], observers: &[[f64; 2]]) -> f64 {
        let distance = observers
            .iter()
            .map(|p| (p[0] - position[0]).hypot(p[1] - position[1]))
            .fold(f64::INFINITY, f64::min);
        self.density_for_distance(distance)
    }

    fn density_for_distance(&self, distance: f64) -> f64 {
        let smooth = |t: f64| {
            let t = t.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        if distance <= self.near {
            1.
        } else if distance < self.sparse {
            1. + (self.sparse_density - 1.)
                * smooth((distance - self.near) / (self.sparse - self.near))
        } else {
            self.sparse_density * (1. - smooth((distance - self.sparse) / (self.end - self.sparse)))
        }
    }

    /// A site never changes its random threshold as the observer moves.
    pub fn visible(
        &self,
        instance: &VegetationInstance,
        observers: &[[f64; 2]],
    ) -> Result<bool, String> {
        let density = self.density_at([instance.position[0], instance.position[2]], observers)?;
        let threshold = unit(hash(
            self.seed,
            i64::from(instance.site[0]),
            i64::from(instance.site[1]),
            8,
        ));
        Ok(threshold < density)
    }
    /// Filter a collection while validating the observer list only once.
    pub fn filter<'a>(
        &self,
        instances: impl IntoIterator<Item = &'a VegetationInstance>,
        observers: &[[f64; 2]],
    ) -> Result<Vec<VegetationInstance>, String> {
        self.density_at([0., 0.], observers)?;
        self.filter_by_distance(instances, |position| {
            observers
                .iter()
                .map(|p| (p[0] - position[0]).hypot(p[1] - position[1]))
                .fold(f64::INFINITY, f64::min)
        })
    }

    /// Filter using a caller's spatial index. The callback returns distance
    /// to the closest observer in world units.
    pub fn filter_by_distance<'a>(
        &self,
        instances: impl IntoIterator<Item = &'a VegetationInstance>,
        mut distance: impl FnMut([f64; 2]) -> f64,
    ) -> Result<Vec<VegetationInstance>, String> {
        let mut result = Vec::new();
        for instance in instances {
            let position = [instance.position[0], instance.position[2]];
            if !position.iter().all(|v| v.is_finite()) {
                return Err("Invalid vegetation position".into());
            }
            let threshold = unit(hash(
                self.seed,
                i64::from(instance.site[0]),
                i64::from(instance.site[1]),
                8,
            ));
            let distance = distance(position);
            if distance.is_nan() || distance < 0. {
                return Err("Invalid vegetation observer distance".into());
            }
            if threshold < self.density_for_distance(distance) {
                result.push(*instance);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "release-mode vegetation visibility benchmark"]
    fn benchmark_dense_vegetation_visibility() {
        use std::{hint::black_box, time::Instant};
        let items: Vec<_> = (0..200_000)
            .map(|i| VegetationInstance {
                site: [i % 500, i / 500],
                species: 1,
                position: [f64::from(i % 500) - 250., 0., f64::from(i / 500) - 200.],
                yaw_degrees: 0.,
                scale: 1.,
            })
            .collect();
        let lod = VegetationLod::new(80., 140., 220., 0.3, 42).unwrap();
        let start = Instant::now();
        let mut count = 0;
        for _ in 0..20 {
            count += black_box(lod.filter(black_box(&items), &[[0., 0.]]).unwrap()).len();
        }
        eprintln!(
            "20 visibility passes, {count} instances: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn rolling_site_rows_match_direct_sampling() {
        for first_z in [i64::from(i32::MIN), -7, i64::from(i32::MAX) - 8] {
            for density in [0., 0.1, 0.9, 1.] {
                let settings = VegetationSettings {
                    density,
                    ..settings()
                };
                let mut rows = SiteRows::new(-12, first_z, 19);
                for z in first_z..first_z + 8 {
                    rows.advance(&settings, z);
                    for nz in z - 2..=z + 2 {
                        for nx in -14..=8 {
                            assert_eq!(rows.get(nx, nz), site(&settings, nx, nz));
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "release-mode dense vegetation generation benchmark"]
    fn benchmark_dense_vegetation_scatter() {
        use std::{hint::black_box, time::Instant};
        for (width, repeats) in [(16, 200), (256, 5)] {
            let region = VegetationRegion {
                min: [-32, -32],
                max: [-32 + width, -32 + width],
            };
            let start = Instant::now();
            let mut count = 0;
            for _ in 0..repeats {
                count +=
                    black_box(scatter_vegetation(settings(), region, &species(), flat).unwrap())
                        .len();
            }
            eprintln!(
                "width {width}, repeats {repeats}, instances {count}: {:?}",
                start.elapsed()
            );
        }
    }

    fn settings() -> VegetationSettings {
        VegetationSettings {
            spacing: 2.,
            density: 0.9,
            max_slope_degrees: 35.,
            seed: 42,
        }
    }
    fn species() -> [VegetationSpecies; 2] {
        [
            VegetationSpecies {
                id: 1,
                weight: 3.,
                scale: [0.8, 1.2],
            },
            VegetationSpecies {
                id: 2,
                weight: 1.,
                scale: [1., 2.],
            },
        ]
    }
    fn flat(_: f64, _: f64) -> Result<Option<VegetationSurface>, String> {
        Ok(Some(VegetationSurface {
            height: 5.,
            normal: [0., 1., 0.],
            density: 1.,
        }))
    }

    #[test]
    fn detail_density_is_monotonic_and_stable_across_observers() {
        let lod = VegetationLod::new(10., 30., 50., 0.25, 9).unwrap();
        assert_eq!(lod.density_at([0., 0.], &[[0., 0.]]).unwrap(), 1.);
        assert_eq!(lod.density_at([0., 0.], &[[30., 0.]]).unwrap(), 0.25);
        assert_eq!(lod.density_at([0., 0.], &[[50., 0.]]).unwrap(), 0.);
        assert_eq!(
            lod.density_at([0., 0.], &[[50., 0.], [0., 0.]]).unwrap(),
            1.
        );
        for i in 0..100 {
            let item = VegetationInstance {
                site: [i, 0],
                species: 1,
                position: [0.; 3],
                yaw_degrees: 0.,
                scale: 1.,
            };
            let near = lod.visible(&item, &[[10., 0.]]).unwrap();
            let mid = lod.visible(&item, &[[30., 0.]]).unwrap();
            let far = lod.visible(&item, &[[40., 0.]]).unwrap();
            assert!(near && (!far || mid));
            assert!(!lod.visible(&item, &[[50., 0.]]).unwrap());
        }
        let items: Vec<_> = (0..100)
            .map(|i| VegetationInstance {
                site: [i, 0],
                species: 1,
                position: [0.; 3],
                yaw_degrees: 0.,
                scale: 1.,
            })
            .collect();
        let filtered = lod.filter(&items, &[[30., 0.]]).unwrap();
        let expected: Vec<_> = items
            .iter()
            .copied()
            .filter(|item| lod.visible(item, &[[30., 0.]]).unwrap())
            .collect();
        assert_eq!(filtered, expected);
        assert!(VegetationLod::new(10., 10., 50., 0.5, 0).is_err());
        assert!(lod.density_at([0., 0.], &[]).is_err());
    }

    #[test]
    fn chunks_match_and_spacing_is_respected() {
        let region = |min, max| VegetationRegion { min, max };
        let all =
            scatter_vegetation(settings(), region([-8, -6], [8, 6]), &species(), flat).unwrap();
        let left =
            scatter_vegetation(settings(), region([-8, -6], [0, 6]), &species(), flat).unwrap();
        let right =
            scatter_vegetation(settings(), region([0, -6], [8, 6]), &species(), flat).unwrap();
        assert!(!all.is_empty());
        let mut joined = left;
        joined.extend(right);
        for item in &all {
            assert!(joined.contains(item));
        }
        assert_eq!(all.len(), joined.len());
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(
                    (a.position[0] - b.position[0]).hypot(a.position[2] - b.position[2])
                        >= settings().spacing
                );
            }
        }
    }

    #[test]
    fn masks_slopes_and_invalid_inputs_are_handled() {
        let region = VegetationRegion {
            min: [0, 0],
            max: [10, 10],
        };
        let steep = |_, _| {
            Ok(Some(VegetationSurface {
                height: 0.,
                normal: [1., 0., 0.],
                density: 1.,
            }))
        };
        assert!(scatter_vegetation(settings(), region, &species(), steep)
            .unwrap()
            .is_empty());
        let masked = |_, _| {
            Ok(Some(VegetationSurface {
                height: 0.,
                normal: [0., 1., 0.],
                density: 0.,
            }))
        };
        assert!(scatter_vegetation(settings(), region, &species(), masked)
            .unwrap()
            .is_empty());
        assert!(scatter_vegetation(
            VegetationSettings {
                spacing: f64::NAN,
                ..settings()
            },
            region,
            &species(),
            flat
        )
        .is_err());
        assert!(
            scatter_vegetation(settings(), region, &[species()[0], species()[0]], flat).is_err()
        );
        assert!(scatter_vegetation(
            settings(),
            VegetationRegion {
                min: [i32::MIN; 2],
                max: [i32::MAX; 2]
            },
            &species(),
            flat
        )
        .is_err());
        assert!(scatter_vegetation(
            settings(),
            VegetationRegion {
                min: [0, i32::MIN],
                max: [0, i32::MAX]
            },
            &species(),
            flat
        )
        .unwrap()
        .is_empty());
    }
}
