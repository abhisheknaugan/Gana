use gana_core::{
    scatter_vegetation, PartitionBounds, VegetationInstance, VegetationLod, VegetationProfile,
    VegetationRegion, VegetationSettings, VegetationSpecies, VegetationSurface,
};
use std::{
    cmp::{Ordering, Reverse},
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

/// Changes made to the resident vegetation cache by an update.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VegetationUpdate {
    pub loaded: Vec<[i32; 2]>,
    pub unloaded: Vec<[i32; 2]>,
    /// Desired chunks still waiting for generation.
    pub pending: usize,
}

/// CPU residency estimates, excluding allocator and tree-node overhead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VegetationStreamMetrics {
    pub resident_chunks: usize,
    pub resident_instances: usize,
    pub instance_capacity_bytes: usize,
    pub generated_chunks: u64,
}

/// Work performed while selecting resident placements for observers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VegetationVisibilityStats {
    pub tested_chunks: usize,
    pub rejected_chunks: usize,
    pub tested_instances: usize,
    pub visible_instances: usize,
}

/// Result of an atomic terrain sculpt and vegetation invalidation.
#[derive(Debug, PartialEq, Eq)]
pub struct VegetationTerrainEdit {
    pub grid_bounds: [[usize; 2]; 2],
    pub invalidated: Vec<[i32; 2]>,
}

struct VegetationSelection {
    observers: Vec<[f64; 2]>,
    ranked: Vec<[i32; 2]>,
    desired: BTreeSet<[i32; 2]>,
    complete: bool,
}

#[derive(Clone, Copy)]
struct RankedChunk {
    chunk: [i32; 2],
    distance: f64,
}

impl PartialEq for RankedChunk {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RankedChunk {}

impl PartialOrd for RankedChunk {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedChunk {
    fn cmp(&self, other: &Self) -> Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then(self.chunk.cmp(&other.chunk))
    }
}

/// Bounded, deterministic CPU-side vegetation residency around world observers.
pub struct VegetationStream {
    settings: VegetationSettings,
    species: Vec<VegetationSpecies>,
    lod: VegetationLod,
    sites_per_chunk: i32,
    max_chunks: usize,
    chunks: BTreeMap<[i32; 2], Vec<VegetationInstance>>,
    generated_chunks: u64,
    selection: Option<VegetationSelection>,
    revision: std::sync::Arc<()>,
}

impl VegetationStream {
    pub fn new(
        settings: VegetationSettings,
        species: Vec<VegetationSpecies>,
        lod: VegetationLod,
        sites_per_chunk: i32,
        max_chunks: usize,
    ) -> Result<Self, String> {
        if sites_per_chunk <= 0 || max_chunks == 0 {
            return Err("Invalid vegetation residency limits".into());
        }
        scatter_vegetation(
            settings,
            VegetationRegion {
                min: [0, 0],
                max: [0, 0],
            },
            &species,
            |_, _| Ok(None),
        )?;
        Ok(Self {
            settings,
            species,
            lod,
            sites_per_chunk,
            max_chunks,
            chunks: BTreeMap::new(),
            generated_chunks: 0,
            selection: None,
            revision: std::sync::Arc::new(()),
        })
    }

    pub fn from_profile(
        profile: &VegetationProfile,
        sites_per_chunk: i32,
        max_chunks: usize,
    ) -> Result<Self, String> {
        Self::new(
            profile.settings(),
            profile.species().to_vec(),
            profile.lod(),
            sites_per_chunk,
            max_chunks,
        )
    }

    /// Create a stream from the scene's saved profile, if one is configured.
    pub fn from_scene(
        scene: &gana_core::Scene,
        sites_per_chunk: i32,
        max_chunks: usize,
    ) -> Result<Option<Self>, String> {
        scene
            .vegetation_profile
            .as_ref()
            .map(|profile| Self::from_profile(profile, sites_per_chunk, max_chunks))
            .transpose()
    }

    pub fn profile(&self) -> Result<VegetationProfile, String> {
        VegetationProfile::new(self.settings, self.species.clone(), self.lod)
    }

    /// Apply a validated profile. Distance-only changes preserve generated
    /// chunks. Placement changes evict all chunks for budgeted regeneration.
    pub fn set_profile(&mut self, profile: &VegetationProfile) -> Vec<[i32; 2]> {
        let placement_changed =
            self.settings != profile.settings() || self.species != profile.species();
        self.settings = profile.settings();
        self.species = profile.species().to_vec();
        self.lod = profile.lod();
        self.selection = None;
        self.revision = std::sync::Arc::new(());
        if placement_changed {
            let removed = self.chunks.keys().copied().collect();
            self.chunks.clear();
            removed
        } else {
            Vec::new()
        }
    }

    fn region(&self, chunk: [i32; 2]) -> Result<VegetationRegion, String> {
        let mut min = [0; 2];
        let mut max = [0; 2];
        for axis in 0..2 {
            min[axis] = chunk[axis]
                .checked_mul(self.sites_per_chunk)
                .ok_or("Vegetation coordinate overflow")?;
            max[axis] = min[axis]
                .checked_add(self.sites_per_chunk)
                .ok_or("Vegetation coordinate overflow")?;
        }
        Ok(VegetationRegion { min, max })
    }

    fn scatter_chunk(
        &self,
        region: VegetationRegion,
        surface: &mut impl FnMut(f64, f64) -> Result<Option<VegetationSurface>, String>,
    ) -> Result<Vec<VegetationInstance>, String> {
        let side = gana_core::MAX_VEGETATION_CANDIDATES.isqrt() as usize;
        let mut instances = Vec::new();
        for z in (i64::from(region.min[1])..i64::from(region.max[1])).step_by(side) {
            for x in (i64::from(region.min[0])..i64::from(region.max[0])).step_by(side) {
                let tile = VegetationRegion {
                    min: [x as i32, z as i32],
                    max: [
                        (x + side as i64).min(i64::from(region.max[0])) as i32,
                        (z + side as i64).min(i64::from(region.max[1])) as i32,
                    ],
                };
                let mut generated =
                    scatter_vegetation(self.settings, tile, &self.species, &mut *surface)?;
                instances
                    .try_reserve(generated.len())
                    .map_err(|_| "Vegetation allocation failed")?;
                instances.append(&mut generated);
            }
        }
        Ok(instances)
    }

    /// Generate all missing chunks. Sampling errors leave the cache intact.
    pub fn update(
        &mut self,
        observers: &[[f64; 2]],
        surface: impl FnMut(f64, f64) -> Result<Option<VegetationSurface>, String>,
    ) -> Result<VegetationUpdate, String> {
        self.update_budgeted(observers, self.max_chunks, surface)
    }

    /// Generate at most max_loads chunks, nearest first. Repeat on later ticks to
    /// finish loading. Old unwanted chunks are evicted after generation succeeds.
    pub fn update_budgeted(
        &mut self,
        observers: &[[f64; 2]],
        max_loads: usize,
        mut surface: impl FnMut(f64, f64) -> Result<Option<VegetationSurface>, String>,
    ) -> Result<VegetationUpdate, String> {
        if max_loads == 0 {
            return Err("Invalid vegetation generation budget".into());
        }
        if observers.is_empty() || !observers.iter().flatten().all(|v| v.is_finite()) {
            return Err("Invalid vegetation observers".into());
        }
        if self
            .selection
            .as_ref()
            .is_none_or(|s| s.observers != observers)
        {
            self.selection = Some(self.select_chunks(observers)?);
        }
        let selection = self.selection.as_ref().expect("selection was initialized");
        if selection.complete {
            return Ok(VegetationUpdate::default());
        }
        let desired = &selection.desired;
        let mut staged = BTreeMap::new();
        for chunk in selection
            .ranked
            .iter()
            .filter(|chunk| !self.chunks.contains_key(*chunk))
            .take(max_loads)
        {
            let region = self.region(*chunk)?;
            let instances = self.scatter_chunk(region, &mut surface)?;
            staged.insert(*chunk, instances);
        }
        let unloaded: Vec<_> = self
            .chunks
            .keys()
            .filter(|key| !desired.contains(*key))
            .copied()
            .collect();
        let loaded: Vec<_> = staged.keys().copied().collect();
        self.chunks.retain(|key, _| desired.contains(key));
        self.generated_chunks = self.generated_chunks.saturating_add(staged.len() as u64);
        self.chunks.extend(staged);
        if !loaded.is_empty() || !unloaded.is_empty() {
            self.revision = std::sync::Arc::new(());
        }
        let pending = desired
            .iter()
            .filter(|chunk| !self.chunks.contains_key(*chunk))
            .count();
        self.selection
            .as_mut()
            .expect("selection was initialized")
            .complete = pending == 0;
        Ok(VegetationUpdate {
            loaded,
            unloaded,
            pending,
        })
    }

    fn select_chunks(&self, observers: &[[f64; 2]]) -> Result<VegetationSelection, String> {
        let index = crate::world_stream::ObserverIndex::new(observers)?;
        let size = f64::from(self.sites_per_chunk) * self.settings.spacing;
        let radius = self.lod.max_distance();
        let mut queue = BinaryHeap::<Reverse<RankedChunk>>::new();
        let mut visited = BTreeSet::new();
        let enqueue = |chunk: [i32; 2],
                       visited: &mut BTreeSet<[i32; 2]>,
                       queue: &mut BinaryHeap<Reverse<RankedChunk>>| {
            if !visited.insert(chunk) {
                return;
            }
            let bounds = PartitionBounds {
                min: chunk.map(|v| f64::from(v) * size),
                max: chunk.map(|v| (f64::from(v) + 1.) * size),
            };
            let distance = index.distance(bounds);
            if distance <= radius {
                queue.push(Reverse(RankedChunk { chunk, distance }));
            }
        };
        for observer in index.points() {
            let mut chunk = [0; 2];
            for axis in 0..2 {
                let coord = (observer[axis] / size).floor();
                if !coord.is_finite() || coord < f64::from(i32::MIN) || coord > f64::from(i32::MAX)
                {
                    return Err("Vegetation coordinate overflow".into());
                }
                chunk[axis] = coord as i32;
            }
            enqueue(chunk, &mut visited, &mut queue);
        }
        // Expand from every observer in distance order. The nearest retained
        // chunks bound the search even when the authored radius is large.
        let mut nearest = BinaryHeap::<RankedChunk>::new();
        while let Some(Reverse(candidate)) = queue.pop() {
            if nearest.len() >= self.max_chunks
                && nearest
                    .peek()
                    .is_some_and(|worst| candidate.distance > worst.distance)
            {
                break;
            }
            if nearest.len() < self.max_chunks {
                nearest.push(candidate);
            } else if nearest.peek().is_some_and(|worst| candidate < *worst) {
                *nearest.peek_mut().expect("nonempty nearest heap") = candidate;
            }
            for (axis, delta) in [(0, -1), (0, 1), (1, -1), (1, 1)] {
                if let Some(value) = candidate.chunk[axis].checked_add(delta) {
                    let mut neighbor = candidate.chunk;
                    neighbor[axis] = value;
                    enqueue(neighbor, &mut visited, &mut queue);
                }
            }
        }
        let ranked: Vec<_> = nearest
            .into_sorted_vec()
            .into_iter()
            .map(|entry| entry.chunk)
            .collect();
        let desired = ranked.iter().copied().collect();
        Ok(VegetationSelection {
            observers: observers.to_vec(),
            ranked,
            desired,
            complete: false,
        })
    }

    pub fn chunks(&self) -> &BTreeMap<[i32; 2], Vec<VegetationInstance>> {
        &self.chunks
    }

    pub(crate) fn revision(&self) -> &std::sync::Arc<()> {
        &self.revision
    }

    pub fn metrics(&self) -> VegetationStreamMetrics {
        VegetationStreamMetrics {
            resident_chunks: self.chunks.len(),
            resident_instances: self.chunks.values().map(Vec::len).sum(),
            instance_capacity_bytes: self
                .chunks
                .values()
                .map(|v| {
                    v.capacity()
                        .saturating_mul(std::mem::size_of::<VegetationInstance>())
                })
                .sum(),
            generated_chunks: self.generated_chunks,
        }
    }

    /// Invalidate a chunk after terrain or density changes. The next update regenerates it.
    pub fn invalidate(&mut self, chunk: [i32; 2]) -> bool {
        let removed = self.chunks.remove(&chunk).is_some();
        if removed {
            self.revision = std::sync::Arc::new(());
            if let Some(selection) = &mut self.selection {
                selection.complete = false;
            }
        }
        removed
    }

    /// Evict resident chunks intersecting a closed world-space XZ rectangle.
    /// The next budgeted update regenerates desired chunks using the new surface.
    /// Chunk bounds are half-open, so a point on a boundary belongs to the
    /// chunk on its positive side. Invalid bounds leave the cache unchanged.
    pub fn invalidate_bounds(
        &mut self,
        min: [f64; 2],
        max: [f64; 2],
    ) -> Result<Vec<[i32; 2]>, String> {
        if !min.iter().chain(&max).all(|v| v.is_finite())
            || (0..2).any(|axis| min[axis] > max[axis])
        {
            return Err("Invalid vegetation invalidation bounds".into());
        }
        let size = f64::from(self.sites_per_chunk) * self.settings.spacing;
        let affected: Vec<_> = self
            .chunks
            .keys()
            .filter(|chunk| {
                (0..2).all(|axis| {
                    let start = f64::from(chunk[axis]) * size;
                    let end = (f64::from(chunk[axis]) + 1.) * size;
                    start <= max[axis] && end > min[axis]
                })
            })
            .copied()
            .collect();
        for chunk in &affected {
            self.invalidate(*chunk);
        }
        Ok(affected)
    }

    /// Invalidate a terrain sculpt's inclusive grid bounds. One neighboring
    /// vertex is included for interpolated height and normal changes. For
    /// tilted terrain, the full allowed height range conservatively covers
    /// both the old and new surface in world space.
    pub fn invalidate_terrain_grid(
        &mut self,
        field: &gana_core::HeightField,
        world: gana_core::Affine,
        bounds: [[usize; 2]; 2],
    ) -> Result<Vec<[i32; 2]>, String> {
        let (width, depth, _) = field.dimensions();
        if bounds[0][0] > bounds[1][0]
            || bounds[0][1] > bounds[1][1]
            || bounds[1][0] >= width
            || bounds[1][1] >= depth
            || !world
                .basis
                .iter()
                .flatten()
                .chain(&world.translation)
                .all(|v| v.is_finite())
        {
            return Err("Invalid vegetation terrain bounds".into());
        }
        let lo = [
            bounds[0][0].saturating_sub(1),
            bounds[0][1].saturating_sub(1),
        ];
        let hi = [
            (bounds[1][0] + 1).min(width - 1),
            (bounds[1][1] + 1).min(depth - 1),
        ];
        let a = field.grid_position(lo[0], lo[1]);
        let b = field.grid_position(hi[0], hi[1]);
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for x in [a[0], b[0]] {
            for y in [-10000., 10000.] {
                for z in [a[2], b[2]] {
                    let point = world.point([x, y, z]);
                    for (axis, value) in [point[0], point[2]].into_iter().enumerate() {
                        if !value.is_finite() {
                            return Err("Vegetation terrain bounds exceed world range".into());
                        }
                        min[axis] = min[axis].min(f64::from(value));
                        max[axis] = max[axis].max(f64::from(value));
                    }
                }
            }
        }
        self.invalidate_bounds(min, max)
    }

    /// Sculpt a heightfield and invalidate affected vegetation together.
    /// Failed edits leave both the field and the cache unchanged. Callers
    /// must refresh any mesh, collision or surface indexes derived from the field.
    pub fn sculpt_terrain(
        &mut self,
        field: &mut gana_core::HeightField,
        world: gana_core::Affine,
        center: [f32; 2],
        brush: gana_core::Brush,
    ) -> Result<Option<VegetationTerrainEdit>, String> {
        if !world
            .basis
            .iter()
            .flatten()
            .chain(&world.translation)
            .all(|v| v.is_finite())
        {
            return Err("Invalid vegetation terrain transform".into());
        }
        let mut staged = field.clone();
        let Some(grid_bounds) = staged.sculpt(center, brush)? else {
            return Ok(None);
        };
        let invalidated = self.invalidate_terrain_grid(&staged, world, grid_bounds)?;
        *field = staged;
        Ok(Some(VegetationTerrainEdit {
            grid_bounds,
            invalidated,
        }))
    }

    /// Sample a cached terrain index with a world-space density mask.
    pub fn update_terrain(
        &mut self,
        observers: &[[f64; 2]],
        terrain: &gana_core::TerrainSurfaceIndex<'_>,
        top: f32,
        bottom: f32,
        density: impl FnMut(f64, f64) -> f64,
    ) -> Result<VegetationUpdate, String> {
        self.update_terrain_budgeted(observers, self.max_chunks, terrain, top, bottom, density)
    }

    /// Terrain-backed generation with a maximum number of new chunks per update.
    pub fn update_terrain_budgeted(
        &mut self,
        observers: &[[f64; 2]],
        max_loads: usize,
        terrain: &gana_core::TerrainSurfaceIndex<'_>,
        top: f32,
        bottom: f32,
        mut density: impl FnMut(f64, f64) -> f64,
    ) -> Result<VegetationUpdate, String> {
        let distance = top - bottom;
        if !top.is_finite() || !bottom.is_finite() || !distance.is_finite() || distance <= 0. {
            return Err("Invalid vegetation ray bounds".into());
        }
        self.update_budgeted(observers, max_loads, |x, z| {
            let hit = terrain.raycast([x as f32, top, z as f32], [0., -1., 0.], distance, None)?;
            Ok(hit.map(|hit| VegetationSurface {
                height: f64::from(hit.position[1]),
                normal: hit.normal.map(f64::from),
                density: density(x, z),
            }))
        })
    }

    /// Generate against the runtime's cached terrain collision surfaces.
    /// No terrain produces empty chunks. Density is evaluated in world XZ.
    pub fn update_collision_budgeted(
        &mut self,
        observers: &[[f64; 2]],
        max_loads: usize,
        terrain: &crate::TerrainCollision,
        mut density: impl FnMut(f64, f64) -> f64,
    ) -> Result<VegetationUpdate, String> {
        let bounds = terrain.height_bounds();
        self.update_budgeted(observers, max_loads, |x, z| {
            let Some([floor, ceiling]) = bounds else {
                return Ok(None);
            };
            let (px, pz) = (x as f32, z as f32);
            if !px.is_finite() || !pz.is_finite() {
                return Err("Vegetation coordinate exceeds terrain range".into());
            }
            Ok(terrain
                .surface(px, pz, ceiling, floor)
                .map(|(height, normal)| VegetationSurface {
                    height: f64::from(height),
                    normal: normal.map(f64::from),
                    density: density(x, z),
                }))
        })
    }

    pub fn visible(&self, observers: &[[f64; 2]]) -> Result<Vec<VegetationInstance>, String> {
        self.visible_with_stats(observers)
            .map(|(instances, _)| instances)
    }

    /// Report broad-phase rejection and the remaining per-instance LOD work.
    pub fn visible_with_stats(
        &self,
        observers: &[[f64; 2]],
    ) -> Result<(Vec<VegetationInstance>, VegetationVisibilityStats), String> {
        let observers = crate::world_stream::ObserverIndex::new(observers)
            .map_err(|_| "Invalid vegetation observers".to_string())?;
        let mut stats = VegetationVisibilityStats::default();
        let size = f64::from(self.sites_per_chunk) * self.settings.spacing;
        let radius = self.lod.max_distance();
        // Placements are jittered within their source chunk. Reject whole chunks
        // only when even the closest point lies beyond every observer's range.
        let candidates = self
            .chunks
            .iter()
            .filter(|(chunk, instances)| {
                stats.tested_chunks += 1;
                let min = chunk.map(|axis| f64::from(axis) * size);
                let max = chunk.map(|axis| (f64::from(axis) + 1.) * size);
                let distance = observers.distance(PartitionBounds { min, max });
                // Allow for rounding in the independently computed site positions.
                let tolerance = min
                    .iter()
                    .chain(&max)
                    .map(|v| v.abs())
                    .fold(radius.max(1.), f64::max)
                    * f64::EPSILON
                    * 8.;
                let overlaps = distance <= radius + tolerance;
                if overlaps {
                    stats.tested_instances += instances.len();
                } else {
                    stats.rejected_chunks += 1;
                }
                overlaps
            })
            .flat_map(|(_, instances)| instances.iter());
        let visible = self.lod.filter_by_distance(candidates, |point| {
            observers.distance(PartitionBounds {
                min: point,
                max: point,
            })
        })?;
        stats.visible_instances = visible.len();
        Ok((visible, stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_chunks_are_accepted_and_scatter_tiles_preserve_sites() {
        let base = stream();
        let large =
            VegetationStream::new(base.settings, base.species.clone(), base.lod, 1001, 1).unwrap();
        let region = VegetationRegion {
            min: [-1, -1],
            max: [1002, 2],
        };
        let mut tiled = large.scatter_chunk(region, &mut flat).unwrap();
        let mut reference =
            scatter_vegetation(large.settings, region, &large.species, flat).unwrap();
        tiled.sort_by_key(|instance| instance.site);
        reference.sort_by_key(|instance| instance.site);
        assert_eq!(tiled, reference);
    }

    #[test]
    fn indexed_selection_matches_brute_force_with_many_observers() {
        let mut stream = stream();
        stream.lod = VegetationLod::new(10., 100., 1_000_000., 0.4, 3).unwrap();
        let observers: Vec<_> = (0..100)
            .map(|i| [f64::from(i % 10) * 1.3 - 6., f64::from(i / 10) * 1.1 - 5.])
            .collect();
        let selected = stream.select_chunks(&observers).unwrap();
        let size = f64::from(stream.sites_per_chunk) * stream.settings.spacing;
        let mut brute = Vec::new();
        for x in -4..=4 {
            for z in -4..=4 {
                let min = [f64::from(x) * size, f64::from(z) * size];
                let max = [(f64::from(x) + 1.) * size, (f64::from(z) + 1.) * size];
                let distance = observers
                    .iter()
                    .map(|p| {
                        let dx = (min[0] - p[0]).max(0.).max(p[0] - max[0]);
                        let dz = (min[1] - p[1]).max(0.).max(p[1] - max[1]);
                        dx.hypot(dz)
                    })
                    .fold(f64::INFINITY, f64::min);
                brute.push(RankedChunk {
                    chunk: [x, z],
                    distance,
                });
            }
        }
        brute.sort();
        let expected: Vec<_> = brute
            .into_iter()
            .take(stream.max_chunks)
            .map(|r| r.chunk)
            .collect();
        assert_eq!(selected.ranked, expected);
        stream.update(&observers, flat).unwrap();
        assert!(stream
            .update(&observers, |_, _| panic!("cached selection"))
            .unwrap()
            .loaded
            .is_empty());
        let instances: Vec<_> = stream.chunks.values().flatten().collect();
        assert_eq!(
            stream.visible(&observers).unwrap(),
            stream.lod.filter(instances, &observers).unwrap()
        );
        assert!(stream.update(&[[f64::NAN, 0.]], flat).is_err());
    }

    #[test]
    fn nearest_heap_matches_multi_observer_ranking() {
        let stream = stream();
        for observer in [[0., 0.], [4., 4.], [-8., 8.], [1.25, -2.75], [100., -100.]] {
            let single = stream.select_chunks(&[observer]).unwrap();
            let duplicated = stream.select_chunks(&[observer, observer]).unwrap();
            assert_eq!(single.ranked, duplicated.ranked);
            assert_eq!(single.desired, duplicated.desired);
        }
    }

    #[test]
    fn selection_cache_tracks_observers_profile_and_invalidation() {
        let mut cached = stream();
        let mut reference = stream();
        for observers in [
            vec![[0., 0.]],
            vec![[0., 0.]],
            vec![[1., 2.]],
            vec![[20., -8.], [0., 0.]],
        ] {
            reference.selection = None;
            assert_eq!(
                cached.update_budgeted(&observers, 2, flat),
                reference.update_budgeted(&observers, 2, flat)
            );
            assert_eq!(cached.chunks(), reference.chunks());
        }
        cached.update(&[[0., 0.]], flat).unwrap();
        assert!(cached.selection.as_ref().unwrap().complete);
        let chunk = *cached.chunks().keys().next().unwrap();
        assert!(cached.invalidate(chunk));
        assert!(!cached.selection.as_ref().unwrap().complete);
        assert_eq!(
            cached.update(&[[0., 0.]], flat).unwrap().loaded,
            vec![chunk]
        );
        let profile = cached.profile().unwrap();
        cached.set_profile(&profile);
        assert!(cached.selection.is_none());
        assert!(cached.update(&[[f64::NAN, 0.]], flat).is_err());
        assert!(cached.selection.is_none());
        assert!(cached.update(&[[0., 0.]], flat).unwrap().loaded.is_empty());
    }

    #[test]
    #[ignore = "release-mode vegetation selection benchmark"]
    fn benchmark_stationary_vegetation_selection() {
        use std::{hint::black_box, time::Instant};
        let mut stream = VegetationStream::new(
            VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [1., 1.],
            }],
            VegetationLod::new(100., 400., 900., 0.4, 3).unwrap(),
            8,
            256,
        )
        .unwrap();
        let observers = [[0., 0.]];
        stream.update(&observers, |_, _| Ok(None)).unwrap();
        let start = Instant::now();
        for _ in 0..20 {
            black_box(stream.select_chunks(black_box(&observers)).unwrap());
        }
        eprintln!("recompute selection: {:?}", start.elapsed());
        let start = Instant::now();
        for _ in 0..20 {
            black_box(
                stream
                    .update_budgeted(black_box(&observers), 1, |_, _| {
                        panic!("unexpected generation")
                    })
                    .unwrap(),
            );
        }
        eprintln!("cached update: {:?}", start.elapsed());
    }

    fn stream() -> VegetationStream {
        VegetationStream::new(
            VegetationSettings {
                spacing: 2.,
                density: 1.,
                max_slope_degrees: 45.,
                seed: 7,
            },
            vec![VegetationSpecies {
                id: 1,
                weight: 1.,
                scale: [0.8, 1.2],
            }],
            VegetationLod::new(3., 6., 9., 0.4, 3).unwrap(),
            4,
            8,
        )
        .unwrap()
    }
    fn flat(x: f64, z: f64) -> Result<Option<VegetationSurface>, String> {
        Ok(Some(VegetationSurface {
            height: x + z,
            normal: [0., 1., 0.],
            density: 1.,
        }))
    }

    #[test]
    fn budgeted_updates_converge_without_regenerating_resident_chunks() {
        let mut limited = stream();
        let mut full = stream();
        let expected = full.update(&[[0., 0.]], flat).unwrap();
        let first = limited.update_budgeted(&[[0., 0.]], 1, flat).unwrap();
        assert_eq!(first.loaded.len(), 1);
        assert_eq!(first.pending, expected.loaded.len() - 1);
        let mut pending = first.pending;
        while pending > 0 {
            let update = limited.update_budgeted(&[[0., 0.]], 1, flat).unwrap();
            assert_eq!(update.loaded.len(), 1);
            assert!(update.pending < pending);
            pending = update.pending;
        }
        assert_eq!(limited.chunks(), full.chunks());
        let snapshot = limited.chunks().clone();
        assert!(limited.update_budgeted(&[[0., 0.]], 0, flat).is_err());
        assert_eq!(limited.chunks(), &snapshot);
    }

    #[test]
    fn chunk_visibility_matches_full_scan_after_observer_moves() {
        let mut stream = stream();
        stream.update(&[[-12., -12.], [12., 12.]], flat).unwrap();
        for observers in [
            vec![[-12., -12.]],
            vec![[12., 12.], [-12., -12.]],
            vec![[1000., -1000.]],
            vec![[0., 0.], [8., -8.]],
        ] {
            let expected = stream
                .lod
                .filter(stream.chunks.values().flatten(), &observers)
                .unwrap();
            assert_eq!(stream.visible(&observers).unwrap(), expected);
        }
        assert!(stream.visible(&[]).is_err());
        assert!(stream.visible(&[[f64::NAN, 0.]]).is_err());
        let (visible, stats) = stream.visible_with_stats(&[[1000., -1000.]]).unwrap();
        assert!(visible.is_empty());
        assert!(stats.tested_chunks > 0);
        assert_eq!(stats.rejected_chunks, stats.tested_chunks);
        assert_eq!(stats.tested_instances, 0);
    }

    #[test]
    fn scene_profile_initializes_runtime_stream() {
        let original = stream();
        let mut scene = gana_core::Scene::default();
        assert!(VegetationStream::from_scene(&scene, 4, 8)
            .unwrap()
            .is_none());
        scene.vegetation_profile = Some(original.profile().unwrap());
        let restored = VegetationStream::from_scene(&scene, 4, 8).unwrap().unwrap();
        assert_eq!(restored.profile().unwrap(), original.profile().unwrap());
        assert!(VegetationStream::from_scene(&scene, 0, 8).is_err());
    }

    #[test]
    fn saved_profile_reproduces_stream() {
        let mut original = stream();
        let profile = original.profile().unwrap();
        let decoded = VegetationProfile::decode(&profile.encode().unwrap()).unwrap();
        let mut restored = VegetationStream::from_profile(&decoded, 4, 8).unwrap();
        original.update(&[[0., 0.]], flat).unwrap();
        restored.update(&[[0., 0.]], flat).unwrap();
        assert_eq!(original.chunks(), restored.chunks());
        assert_eq!(
            original.visible(&[[0., 0.]]).unwrap(),
            restored.visible(&[[0., 0.]]).unwrap()
        );
    }

    #[test]
    fn metrics_track_residency_and_successful_generation() {
        let mut stream = stream();
        assert_eq!(stream.metrics(), VegetationStreamMetrics::default());
        let update = stream.update_budgeted(&[[0., 0.]], 1, flat).unwrap();
        let metrics = stream.metrics();
        assert_eq!(metrics.resident_chunks, 1);
        assert_eq!(metrics.generated_chunks, 1);
        assert_eq!(
            metrics.resident_instances,
            stream.chunks().values().map(Vec::len).sum::<usize>()
        );
        assert!(
            metrics.instance_capacity_bytes
                >= metrics.resident_instances * std::mem::size_of::<VegetationInstance>()
        );
        stream.invalidate(update.loaded[0]);
        assert_eq!(stream.metrics().resident_chunks, 0);
        assert_eq!(stream.metrics().generated_chunks, 1);
        assert!(stream
            .update(&[[0., 0.]], |_, _| Err("failed".into()))
            .is_err());
        assert_eq!(stream.metrics().generated_chunks, 1);
    }

    #[test]
    fn collision_surfaces_match_indexed_terrain_sampling() {
        use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset, Transform};
        let field = HeightField::flat(65, 65, 1., 4.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform::default(),
        });
        let collision = crate::TerrainCollision::new(&scene).unwrap();
        assert_eq!(collision.height_bounds(), Some([4., 4.]));
        let index = scene.terrain_surface_index().unwrap();
        let mut indexed = stream();
        let mut cached = stream();
        indexed
            .update_terrain(
                &[[0., 0.]],
                &index,
                20.,
                -10.,
                |x, _| if x < 0. { 1. } else { 0. },
            )
            .unwrap();
        cached
            .update_collision_budgeted(
                &[[0., 0.]],
                8,
                &collision,
                |x, _| if x < 0. { 1. } else { 0. },
            )
            .unwrap();
        assert_eq!(indexed.chunks(), cached.chunks());
        assert!(crate::TerrainCollision::new(&Scene::default())
            .unwrap()
            .height_bounds()
            .is_none());
    }

    #[test]
    fn streams_from_cached_terrain_and_respects_mask() {
        use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset, Transform};
        let field = HeightField::flat(65, 65, 1., 4.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform::default(),
        });
        let terrain = scene.terrain_surface_index().unwrap();
        let mut stream = stream();
        stream
            .update_terrain(&[[0., 0.]], &terrain, 20., -10., |x, _| {
                if x < 0. {
                    1.
                } else {
                    0.
                }
            })
            .unwrap();
        let instances = stream.visible(&[[0., 0.]]).unwrap();
        assert!(!instances.is_empty());
        assert!(instances
            .iter()
            .all(|v| v.position[0] < 0. && (v.position[1] - 4.).abs() < 0.001));
        assert!(stream
            .update_terrain(&[[0., 0.]], &terrain, -10., 20., |_, _| 1.)
            .is_err());
    }

    #[test]
    fn streams_deterministic_chunks_with_stable_density() {
        let mut a = stream();
        let update = a.update(&[[0., 0.]], flat).unwrap();
        assert!(!update.loaded.is_empty());
        assert!(a.chunks().len() <= 8);
        let snapshot = a.chunks().clone();
        assert!(a.update(&[[0., 0.]], flat).unwrap().loaded.is_empty());
        assert_eq!(a.chunks(), &snapshot);
        let mut b = stream();
        b.update(&[[0., 0.]], flat).unwrap();
        assert_eq!(a.chunks(), b.chunks());
        let visible = a.visible(&[[0., 0.]]).unwrap();
        assert!(!visible.is_empty());
        assert!(visible.len() <= a.chunks().values().map(Vec::len).sum());
        let moved = a.update(&[[100., 100.]], flat).unwrap();
        assert!(!moved.loaded.is_empty() && !moved.unloaded.is_empty());
        assert!(a.visible(&[[0., 0.]]).unwrap().is_empty());
    }

    #[test]
    fn failed_generation_preserves_residency_and_invalidation_regenerates() {
        let mut stream = stream();
        stream.update(&[[0., 0.]], flat).unwrap();
        let snapshot = stream.chunks().clone();
        assert!(stream
            .update(&[[100., 100.]], |_, _| Err("terrain unavailable".into()))
            .is_err());
        assert_eq!(stream.chunks(), &snapshot);
        let chunk = *stream.chunks().keys().next().unwrap();
        assert!(stream.invalidate(chunk));
        let update = stream.update(&[[0., 0.]], flat).unwrap();
        assert!(update.loaded.contains(&chunk));
        assert_eq!(stream.chunks(), &snapshot);
        assert!(stream.update(&[], flat).is_err());
        assert!(stream.visible(&[[f64::NAN, 0.]]).is_err());
    }

    #[test]
    fn sculpt_transaction_updates_surface_and_only_rebuilds_affected_chunks() {
        use gana_core::{Affine, Brush, BrushMode, HeightField};
        let mut field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mut stream = stream();
        let sample = |field: &HeightField, x: f64, z: f64| {
            Ok(field
                .sample(x as f32, z as f32)
                .map(|height| VegetationSurface {
                    height: f64::from(height),
                    normal: [0., 1., 0.],
                    density: 1.,
                }))
        };
        stream
            .update(&[[0., 0.]], |x, z| sample(&field, x, z))
            .unwrap();
        let before = stream.chunks().clone();
        let brush = Brush {
            mode: BrushMode::Raise,
            radius: 2.,
            strength: 3.,
        };
        let edit = stream
            .sculpt_terrain(&mut field, Affine::default(), [0., 0.], brush)
            .unwrap()
            .unwrap();
        assert!(!edit.invalidated.is_empty());
        assert!(stream.chunks().len() < before.len());
        assert!(field.sample(0., 0.).unwrap() > 0.);
        let update = stream
            .update(&[[0., 0.]], |x, z| sample(&field, x, z))
            .unwrap();
        assert_eq!(update.loaded, edit.invalidated);
        assert!(stream
            .chunks()
            .values()
            .flatten()
            .any(|v| v.position[1] > 0.));
        let cache = stream.chunks().clone();
        let heights = field.heights().to_vec();
        let mut invalid = Affine::default();
        invalid.translation[0] = f32::NAN;
        assert!(stream
            .sculpt_terrain(&mut field, invalid, [0., 0.], brush)
            .is_err());
        assert_eq!(stream.chunks(), &cache);
        assert_eq!(field.heights(), heights);
        assert!(stream
            .sculpt_terrain(&mut field, Affine::default(), [100., 100.], brush)
            .unwrap()
            .is_none());
    }

    #[test]
    fn sculpt_grid_bounds_invalidate_transformed_terrain() {
        use gana_core::{Affine, Brush, BrushMode, HeightField, Transform};
        let mut field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let mut stream = stream();
        stream.update(&[[0., 0.]], flat).unwrap();
        let changed = field
            .sculpt(
                [0., 0.],
                Brush {
                    mode: BrushMode::Raise,
                    radius: 1.1,
                    strength: 2.,
                },
            )
            .unwrap()
            .unwrap();
        let removed = stream
            .invalidate_terrain_grid(&field, Affine::default(), changed)
            .unwrap();
        assert!(removed.contains(&[0, 0]));
        assert!(removed.contains(&[-1, -1]));
        assert!(!stream.chunks().is_empty());
        let snapshot = stream.chunks().clone();
        assert!(stream
            .invalidate_terrain_grid(&field, Affine::default(), [[0, 0], [17, 0]])
            .is_err());
        assert_eq!(stream.chunks(), &snapshot);
        let world = Affine::from_transform(&Transform {
            position: [100., 0., 100.],
            rotation: [20., 30., 0.],
            ..Transform::default()
        });
        assert!(!stream
            .invalidate_terrain_grid(&field, world, changed)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn profile_changes_only_regenerate_when_placement_changes() {
        let mut stream = stream();
        stream.update(&[[0., 0.]], flat).unwrap();
        let before = stream.chunks().clone();
        let profile = stream.profile().unwrap();
        assert!(stream.set_profile(&profile).is_empty());
        assert_eq!(stream.chunks(), &before);
        let lod_only = VegetationProfile::new(
            profile.settings(),
            profile.species().to_vec(),
            VegetationLod::new(2., 5., 8., 0.2, 4).unwrap(),
        )
        .unwrap();
        assert!(stream.set_profile(&lod_only).is_empty());
        assert_eq!(stream.chunks(), &before);
        let mut settings = profile.settings();
        settings.seed += 1;
        let changed =
            VegetationProfile::new(settings, profile.species().to_vec(), lod_only.lod()).unwrap();
        let removed = stream.set_profile(&changed);
        assert_eq!(removed.len(), before.len());
        assert!(stream.chunks().is_empty());
        let update = stream.update_budgeted(&[[0., 0.]], 1, flat).unwrap();
        assert_eq!(update.loaded.len(), 1);
        assert_eq!(stream.profile().unwrap().settings(), settings);
    }

    #[test]
    fn bounds_invalidation_preserves_unaffected_chunks_and_regenerates() {
        let mut stream = stream();
        stream.update(&[[0., 0.]], flat).unwrap();
        let before = stream.chunks().clone();
        let removed = stream.invalidate_bounds([0., 0.], [0., 0.]).unwrap();
        assert_eq!(removed, vec![[0, 0]]);
        assert_eq!(stream.chunks().len(), before.len() - 1);
        for (key, value) in stream.chunks() {
            assert_eq!(Some(value), before.get(key));
        }
        let remaining = stream.chunks().clone();
        assert!(stream.invalidate_bounds([f64::NAN, 0.], [1., 1.]).is_err());
        assert!(stream.invalidate_bounds([1., 0.], [0., 1.]).is_err());
        assert_eq!(stream.chunks(), &remaining);
        let update = stream.update_budgeted(&[[0., 0.]], 1, flat).unwrap();
        assert_eq!(update.loaded, removed);
        assert_eq!(stream.chunks(), &before);
    }

    #[test]
    fn bounds_invalidation_handles_negative_and_shared_edges() {
        let mut stream = stream();
        stream.update(&[[0., 0.]], flat).unwrap();
        let size = f64::from(stream.sites_per_chunk) * stream.settings.spacing;
        let removed = stream.invalidate_bounds([-size, -size], [0., 0.]).unwrap();
        assert!(removed.contains(&[-1, -1]));
        assert!(removed.contains(&[0, 0]));
        assert!(removed
            .iter()
            .all(|p| p.iter().all(|v| (-1..=0).contains(v))));
        assert!(stream
            .invalidate_bounds([1000., 1000.], [1001., 1001.])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn multiple_observers_share_a_bounded_cache() {
        let mut stream = stream();
        stream.update(&[[0., 0.], [100., 100.]], flat).unwrap();
        assert!(stream.chunks().len() <= 8);
        assert!(
            stream.visible(&[[0., 0.], [100., 100.]]).unwrap().len()
                >= stream.visible(&[[0., 0.]]).unwrap().len()
        );
    }
}
