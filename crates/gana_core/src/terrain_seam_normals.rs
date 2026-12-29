//! Shared height-gradient normals for aligned terrain tiles.
use super::{
    aligned_tiles_from_assets, layout_from_assets, layout_with_pairs, tile_bounds, validate_pair,
};
#[cfg(test)]
use super::{boundaries, layout, report, Tile};
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

#[path = "terrain_seam_alignment.rs"]
mod alignment;

/// Local sample coordinates and normals for one terrain object.
pub type TerrainEdgeNormals = BTreeMap<[usize; 2], [f32; 3]>;
/// Object IDs mapped to their shared-border normal overrides.
pub type TerrainSeamNormals = BTreeMap<u64, TerrainEdgeNormals>;

/// Immutable, validated border normals for a heightfield of known dimensions.
/// Clones share the samples with render caches.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainEdgeNormalSet {
    dimensions: [usize; 2],
    normals: Arc<TerrainEdgeNormals>,
}

impl TerrainEdgeNormalSet {
    pub fn new(width: usize, depth: usize, normals: TerrainEdgeNormals) -> Result<Self, String> {
        if width < 2 || depth < 2 {
            return Err("Invalid terrain border dimensions".into());
        }
        for (&[x, z], normal) in &normals {
            let length_squared: f32 = normal.iter().map(|v| v * v).sum();
            if x >= width
                || z >= depth
                || (x != 0 && z != 0 && x != width - 1 && z != depth - 1)
                || !length_squared.is_finite()
                || (length_squared - 1.).abs() > 0.001
            {
                return Err("Invalid terrain border normal".into());
            }
        }
        Ok(Self {
            dimensions: [width, depth],
            normals: Arc::new(normals),
        })
    }

    pub fn dimensions(&self) -> [usize; 2] {
        self.dimensions
    }

    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.normals, &other.normals)
    }
}

impl Deref for TerrainEdgeNormalSet {
    type Target = TerrainEdgeNormals;

    fn deref(&self) -> &Self::Target {
        &self.normals
    }
}

/// Shared border normals indexed by terrain object ID.
pub type TerrainSeamNormalSets = BTreeMap<u64, TerrainEdgeNormalSet>;

struct BakeTile {
    id: u64,
    field: crate::TerrainHeightSnapshot,
    grid: [i64; 2],
}

struct Segment {
    pair: [usize; 2],
    start: [i64; 2],
    width: usize,
    count: usize,
}

fn snapshot_tiles(layout: &[super::Tile<'_>]) -> Vec<BakeTile> {
    layout
        .iter()
        .map(|tile| BakeTile {
            id: tile.id,
            field: tile.field.height_snapshot(),
            grid: tile.grid,
        })
        .collect()
}

/// Resumable pair validation for an aligned, immutable terrain selection.
pub struct TerrainSeamSetup {
    tiles: Vec<BakeTile>,
    bounds: Vec<([i64; 2], [i64; 2])>,
    pairs: Vec<[usize; 2]>,
    next: usize,
    remaining: usize,
    finalizer: Option<SeamFinalizer>,
    alignment: Option<alignment::AlignmentWork>,
    pair_search: Option<super::TouchingPairsWork>,
    pair_tiles: usize,
}

struct SeamFinalizer {
    tiles: Vec<BakeTile>,
    pairs: Vec<[usize; 2]>,
    neighbors: Vec<Vec<usize>>,
    segments: Vec<Segment>,
    next: usize,
    samples: usize,
}

impl TerrainSeamSetup {
    /// Check shared heights for resolved terrain assets without allocating
    /// a map of every border sample. Invalid layouts return an error.
    pub fn heights_match(
        selected: &[(&crate::SceneObject, &crate::TerrainAsset)],
    ) -> Result<bool, String> {
        let tiles = aligned_tiles_from_assets(selected)?;
        let pairs = super::touching_pairs(&tile_bounds(&tiles));
        super::seam_heights_match(&tiles, &pairs)
    }

    /// Begin capturing a selection one tile at a time.
    pub fn begin_capture(count: usize) -> Result<Self, String> {
        if count == 0 {
            return Err("Select at least one terrain object".into());
        }
        Ok(Self {
            tiles: Vec::new(),
            bounds: Vec::new(),
            pairs: Vec::new(),
            next: 0,
            remaining: 0,
            finalizer: None,
            alignment: Some(alignment::AlignmentWork::with_count(count)),
            pair_search: None,
            pair_tiles: count * 2,
        })
    }

    pub fn remaining_capture_tiles(&self) -> usize {
        self.alignment
            .as_ref()
            .map_or(0, |work| work.remaining_capture())
    }

    /// Capture the next immutable placement and height snapshot.
    pub fn capture_tile(
        &mut self,
        object: &crate::SceneObject,
        asset: &crate::TerrainAsset,
    ) -> Result<(), String> {
        self.alignment
            .as_mut()
            .ok_or("Terrain seam input capture is complete")?
            .capture(object, asset)
    }

    /// Capture immutable inputs for resumable placement and grid validation.
    pub fn begin_from_assets(
        selected: &[(&crate::SceneObject, &crate::TerrainAsset)],
    ) -> Result<Self, String> {
        if selected.is_empty() {
            return Err("Select at least one terrain object".into());
        }
        Ok(Self {
            tiles: Vec::new(),
            bounds: Vec::new(),
            pairs: Vec::new(),
            next: 0,
            remaining: 0,
            finalizer: None,
            alignment: Some(alignment::AlignmentWork::new(selected)),
            pair_search: None,
            pair_tiles: selected.len() * 2,
        })
    }

    pub fn remaining_alignment_tiles(&self) -> usize {
        self.alignment.as_ref().map_or(0, |work| work.remaining()) + self.pair_tiles
    }

    /// Advance alignment under a shared work budget.
    pub fn alignment_step(&mut self, budget: usize) -> Result<bool, String> {
        self.alignment_step_with_work(budget).map(|(done, _)| done)
    }

    /// Return completion and budget units consumed. One unit handles one
    /// alignment operation or up to 32 tree insertions, visits or pair emissions.
    pub fn alignment_step_with_work(&mut self, budget: usize) -> Result<(bool, usize), String> {
        let mut budget = budget;
        let mut used = 0;
        if let Some(work) = &mut self.alignment {
            let before = work.remaining();
            let done = work.step(budget)?;
            let consumed = before - work.remaining();
            budget -= consumed;
            used += consumed;
            if !done {
                return Ok((false, used));
            }
            let (tiles, bounds) = self.alignment.take().unwrap().finish();
            self.tiles = tiles;
            self.bounds = bounds;
            self.pair_search = Some(super::TouchingPairsWork::new(&self.bounds));
        }
        if let Some(search) = &mut self.pair_search {
            let before = search.remaining(&self.bounds);
            const SEARCH_OPERATIONS_PER_UNIT: usize = 32;
            let (done, consumed) = search.step_with_work(
                &self.bounds,
                budget.saturating_mul(SEARCH_OPERATIONS_PER_UNIT),
                &mut self.pairs,
            );
            used += consumed.div_ceil(SEARCH_OPERATIONS_PER_UNIT);
            self.pair_tiles -= before - search.remaining(&self.bounds);
            if !done {
                return Ok((false, used));
            }
            self.pair_search = None;
            self.remaining = self.pairs.len();
        }
        Ok((true, used))
    }

    /// Validate bindings, transforms and alignment, then snapshot height data.
    pub fn from_assets(
        selected: &[(&crate::SceneObject, &crate::TerrainAsset)],
    ) -> Result<Self, String> {
        let layout = aligned_tiles_from_assets(selected)?;
        let bounds = tile_bounds(&layout);
        let pairs = super::touching_pairs(&bounds);
        let remaining = pairs.len();
        Ok(Self {
            tiles: snapshot_tiles(&layout),
            bounds,
            pairs,
            next: 0,
            remaining,
            finalizer: None,
            alignment: None,
            pair_search: None,
            pair_tiles: 0,
        })
    }

    pub fn remaining_pairs(&self) -> usize {
        self.remaining
    }

    /// Check at most `max_pairs` tile pairs. Invalid overlaps fail the setup.
    pub fn step(&mut self, max_pairs: usize) -> Result<bool, String> {
        if self.alignment.is_some() || self.pair_search.is_some() {
            return Err("Terrain seam alignment is incomplete".into());
        }
        for _ in 0..max_pairs.min(self.remaining) {
            let [a, b] = self.pairs[self.next];
            validate_pair(&self.bounds, a, b)?;
            self.remaining -= 1;
            self.next += 1;
        }
        Ok(self.remaining == 0)
    }

    /// Number of touching pairs still needing segment construction.
    pub fn remaining_finalize_pairs(&self) -> usize {
        self.finalizer
            .as_ref()
            .map_or(self.pairs.len(), |f| f.pairs.len() - f.next)
    }

    /// Construct at most `max_pairs` shared-border segments after validation.
    pub fn finalize_step(&mut self, max_pairs: usize) -> Result<bool, String> {
        if self.alignment.is_some() || self.pair_search.is_some() || self.remaining != 0 {
            return Err("Terrain seam setup is incomplete".into());
        }
        let finalizer = self.finalizer.get_or_insert_with(|| {
            SeamFinalizer::new(
                std::mem::take(&mut self.tiles),
                std::mem::take(&mut self.pairs),
            )
        });
        finalizer.step(max_pairs);
        Ok(finalizer.next == finalizer.pairs.len())
    }

    pub fn finish(self) -> Result<TerrainSeamBake, String> {
        if self.alignment.is_some() || self.pair_search.is_some() || self.remaining != 0 {
            return Err("Terrain seam setup is incomplete".into());
        }
        if let Some(finalizer) = self.finalizer {
            return finalizer.finish();
        }
        Ok(TerrainSeamBake::from_tiles(self.tiles, self.pairs))
    }
}

impl SeamFinalizer {
    fn new(tiles: Vec<BakeTile>, pairs: Vec<[usize; 2]>) -> Self {
        // Allocate a neighbor list only when a touching pair needs it.
        let neighbors = vec![Vec::new(); tiles.len()];
        let segments = Vec::with_capacity(pairs.len());
        Self {
            tiles,
            pairs,
            neighbors,
            segments,
            next: 0,
            samples: 0,
        }
    }

    fn step(&mut self, budget: usize) {
        let end = self.next.saturating_add(budget).min(self.pairs.len());
        for &[a, b] in &self.pairs[self.next..end] {
            let first = &self.tiles[a];
            let second = &self.tiles[b];
            let (aw, ad, _) = first.field.dimensions();
            let (bw, bd, _) = second.field.dimensions();
            let start = [
                first.grid[0].max(second.grid[0]),
                first.grid[1].max(second.grid[1]),
            ];
            let end = [
                (first.grid[0] + aw as i64 - 1).min(second.grid[0] + bw as i64 - 1),
                (first.grid[1] + ad as i64 - 1).min(second.grid[1] + bd as i64 - 1),
            ];
            let width = (end[0] - start[0] + 1) as usize;
            let count = width * (end[1] - start[1] + 1) as usize;
            // Pairs arrive in lexicographic order. Keep each neighbor list
            // sorted by inserting the earlier tile just before the self entry.
            if self.neighbors[a].is_empty() {
                self.neighbors[a] = vec![a];
            }
            if self.neighbors[b].is_empty() {
                self.neighbors[b] = vec![b];
            }
            self.neighbors[a].push(b);
            let self_index = self.neighbors[b].len() - 1;
            self.neighbors[b].insert(self_index, a);
            self.segments.push(Segment {
                pair: [a, b],
                start,
                width,
                count,
            });
            self.samples += count;
        }
        self.next = end;
    }

    fn finish(self) -> Result<TerrainSeamBake, String> {
        if self.next != self.pairs.len() {
            return Err("Terrain seam finalization is incomplete".into());
        }
        Ok(TerrainSeamBake {
            tiles: self.tiles,
            neighbors: self.neighbors,
            segments: self.segments,
            segment: 0,
            offset: 0,
            run_end: 0,
            run_members: Vec::new(),
            remaining: self.samples,
            normals: TerrainSeamNormals::new(),
        })
    }
}

/// Resumable shared-border normal calculation over an immutable tile snapshot.
pub struct TerrainSeamBake {
    tiles: Vec<BakeTile>,
    neighbors: Vec<Vec<usize>>,
    segments: Vec<Segment>,
    segment: usize,
    offset: usize,
    run_end: usize,
    run_members: Vec<usize>,
    remaining: usize,
    normals: TerrainSeamNormals,
}

/// Converts completed normal maps to shared sets in bounded tile batches.
pub struct TerrainSeamPublisher {
    tiles: std::vec::IntoIter<BakeTile>,
    normals: TerrainSeamNormals,
    sets: TerrainSeamNormalSets,
}

impl TerrainSeamPublisher {
    pub fn remaining_tiles(&self) -> usize {
        self.tiles.len()
    }

    pub fn step(&mut self, budget: usize) -> bool {
        for tile in self.tiles.by_ref().take(budget) {
            if let Some(normals) = self.normals.remove(&tile.id) {
                let (width, depth, _) = tile.field.dimensions();
                self.sets.insert(
                    tile.id,
                    TerrainEdgeNormalSet {
                        dimensions: [width, depth],
                        normals: Arc::new(normals),
                    },
                );
            }
        }
        self.tiles.len() == 0
    }

    /// Return the sets only after every tile has been processed.
    pub fn finish(self) -> Result<TerrainSeamNormalSets, String> {
        if self.tiles.len() != 0 {
            return Err("Terrain seam publication is incomplete".into());
        }
        Ok(self.sets)
    }
}

impl TerrainSeamBake {
    pub fn new(scene: &crate::Scene, objects: &[u64]) -> Result<Self, String> {
        let (layout, pairs) = layout_with_pairs(scene, objects)?;
        Ok(Self::from_layout(layout, pairs))
    }

    /// Build from already resolved scene objects and their terrain assets.
    /// Mesh bindings, transforms and alignment are still validated.
    pub fn from_assets(
        selected: &[(&crate::SceneObject, &crate::TerrainAsset)],
    ) -> Result<Self, String> {
        let (layout, pairs) = layout_from_assets(selected)?;
        Ok(Self::from_layout(layout, pairs))
    }

    fn from_layout(layout: Vec<super::Tile<'_>>, pairs: Vec<[usize; 2]>) -> Self {
        Self::from_tiles(snapshot_tiles(&layout), pairs)
    }

    fn from_tiles(tiles: Vec<BakeTile>, pairs: Vec<[usize; 2]>) -> Self {
        let mut finalizer = SeamFinalizer::new(tiles, pairs);
        finalizer.step(usize::MAX);
        finalizer.finish().expect("All seam pairs were finalized")
    }

    /// Candidate samples include shared corners encountered by multiple pairs.
    pub fn remaining_samples(&self) -> usize {
        self.remaining
    }

    fn update_member_run(&mut self, x: i64, z: i64) {
        let segment = &self.segments[self.segment];
        self.run_members.clear();
        // Membership is constant until a neighboring tile starts or
        // ends along this row or column of the shared segment.
        let axis = usize::from(segment.width == 1);
        let point = [x, z];
        let fixed = 1 - axis;
        self.run_end = if axis == 1 {
            segment.count
        } else {
            self.offset + segment.width - self.offset % segment.width
        };
        for &i in &self.neighbors[segment.pair[0]] {
            let tile = &self.tiles[i];
            let (w, d, _) = tile.field.dimensions();
            let end = [tile.grid[0] + w as i64, tile.grid[1] + d as i64];
            if point[fixed] < tile.grid[fixed] || point[fixed] >= end[fixed] {
                continue;
            }
            if point[axis] < tile.grid[axis] {
                let distance = (tile.grid[axis] - point[axis]) as usize;
                self.run_end = self.run_end.min(self.offset.saturating_add(distance));
            } else if point[axis] < end[axis] {
                self.run_members.push(i);
                let distance = (end[axis] - point[axis]) as usize;
                self.run_end = self.run_end.min(self.offset.saturating_add(distance));
            }
        }
    }

    pub fn step(&mut self, max_samples: usize) -> Result<bool, String> {
        let mut budget = max_samples;
        while budget > 0 && self.segment < self.segments.len() {
            let segment = &self.segments[self.segment];
            let x = segment.start[0] + (self.offset % segment.width) as i64;
            let z = segment.start[1] + (self.offset / segment.width) as i64;
            if self.offset >= self.run_end {
                self.update_member_run(x, z);
            }
            let segment = &self.segments[self.segment];
            let members = &self.run_members;
            // A corner can belong to several pairs. The first two tiles own it.
            if members.len() >= 2 && members[..2] == segment.pair {
                let height = |gx: i64, gz: i64| -> Option<f64> {
                    members.iter().find_map(|&i| {
                        let tile = &self.tiles[i];
                        let (w, d, _) = tile.field.dimensions();
                        let (lx, lz) = (gx - tile.grid[0], gz - tile.grid[1]);
                        if lx < 0 || lz < 0 || lx >= w as i64 || lz >= d as i64 {
                            None
                        } else {
                            Some(f64::from(
                                tile.field.heights()[lz as usize * w + lx as usize],
                            ))
                        }
                    })
                };
                let center = height(x, z).ok_or("Missing shared terrain sample")?;
                if members.iter().any(|&i| {
                    let tile = &self.tiles[i];
                    let (w, _, _) = tile.field.dimensions();
                    let index = (z - tile.grid[1]) as usize * w + (x - tile.grid[0]) as usize;
                    f64::from(tile.field.heights()[index]) != center
                }) {
                    return Err("Repair terrain height seams before calculating normals".into());
                }
                let spacing = f64::from(self.tiles[0].field.dimensions().2);
                let derivative = |minus: Option<f64>, plus: Option<f64>| match (minus, plus) {
                    (Some(a), Some(b)) => (b - a) / (2. * spacing),
                    (Some(a), None) => (center - a) / spacing,
                    (None, Some(b)) => (b - center) / spacing,
                    (None, None) => 0.,
                };
                let dx = derivative(height(x - 1, z), height(x + 1, z));
                let dz = derivative(height(x, z - 1), height(x, z + 1));
                let length = (dx * dx + 1. + dz * dz).sqrt();
                let normal = [
                    (-dx / length) as f32,
                    (1. / length) as f32,
                    (-dz / length) as f32,
                ];
                for &i in members {
                    let tile = &self.tiles[i];
                    self.normals.entry(tile.id).or_default().insert(
                        [(x - tile.grid[0]) as usize, (z - tile.grid[1]) as usize],
                        normal,
                    );
                }
            }
            self.offset += 1;
            self.remaining -= 1;
            budget -= 1;
            if self.offset == segment.count {
                self.segment += 1;
                self.offset = 0;
                self.run_end = 0;
            }
        }
        Ok(self.remaining == 0)
    }

    pub fn finish(self) -> Result<TerrainSeamNormals, String> {
        if self.remaining != 0 {
            return Err("Terrain seam bake is incomplete".into());
        }
        Ok(self.normals)
    }

    /// Publish generated normals without copying or rescanning their samples.
    pub fn into_shared_publisher(self) -> Result<TerrainSeamPublisher, String> {
        if self.remaining != 0 {
            return Err("Terrain seam bake is incomplete".into());
        }
        Ok(TerrainSeamPublisher {
            tiles: self.tiles.into_iter(),
            normals: self.normals,
            sets: TerrainSeamNormalSets::new(),
        })
    }

    /// Publish generated normals without copying or rescanning their samples.
    pub fn finish_shared(self) -> Result<TerrainSeamNormalSets, String> {
        let mut publisher = self.into_shared_publisher()?;
        publisher.step(usize::MAX);
        publisher.finish()
    }
}

impl crate::Scene {
    /// Compute matching normals on shared borders without changing scene assets.
    /// Height seams must already be repaired. Unshared outer edges use one-sided
    /// differences, while shared edges sample both sides of the border.
    pub fn terrain_seam_normals(&self, objects: &[u64]) -> Result<TerrainSeamNormals, String> {
        let mut bake = TerrainSeamBake::new(self, objects)?;
        bake.step(usize::MAX)?;
        bake.finish()
    }

    #[cfg(test)]
    fn terrain_seam_normals_reference(
        &self,
        objects: &[u64],
    ) -> Result<TerrainSeamNormals, String> {
        let tiles = layout(self, objects)?;
        let points = boundaries(&tiles);
        if report(&tiles, &points).mismatched_samples != 0 {
            return Err("Repair terrain height seams before calculating normals".into());
        }
        let spacing = f64::from(tiles[0].field.dimensions().2);
        let mut result = TerrainSeamNormals::new();
        for (&(gx, gz), members) in &points {
            // Each neighbor lies in at least one tile containing the shared sample.
            let height = |x: i64, z: i64| -> Option<f64> {
                members.iter().find_map(|&(index, _)| {
                    let tile: &Tile<'_> = &tiles[index];
                    let (width, depth, _) = tile.field.dimensions();
                    let (lx, lz) = (x - tile.grid[0], z - tile.grid[1]);
                    if lx < 0 || lz < 0 || lx >= width as i64 || lz >= depth as i64 {
                        None
                    } else {
                        Some(f64::from(
                            tile.field.heights()[lz as usize * width + lx as usize],
                        ))
                    }
                })
            };
            let center = height(gx, gz).ok_or("Missing shared terrain sample")?;
            let derivative = |minus: Option<f64>, plus: Option<f64>| match (minus, plus) {
                (Some(a), Some(b)) => (b - a) / (2. * spacing),
                (Some(a), None) => (center - a) / spacing,
                (None, Some(b)) => (b - center) / spacing,
                (None, None) => 0.,
            };
            let dx = derivative(height(gx - 1, gz), height(gx + 1, gz));
            let dz = derivative(height(gx, gz - 1), height(gx, gz + 1));
            let length = (dx * dx + 1. + dz * dz).sqrt();
            let normal = [
                (-dx / length) as f32,
                (1. / length) as f32,
                (-dz / length) as f32,
            ];
            for &(index, sample) in members {
                let tile = &tiles[index];
                let width = tile.field.dimensions().0;
                result
                    .entry(tile.id)
                    .or_default()
                    .insert([sample % width, sample / width], normal);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seam_finalizer_allocates_neighbors_only_for_touching_tiles() {
        let field = crate::HeightField::flat(3, 3, 1., 0.).unwrap();
        let tiles = [[0, 0], [2, 0], [10, 0]]
            .into_iter()
            .enumerate()
            .map(|(id, grid)| BakeTile {
                id: id as u64,
                field: field.height_snapshot(),
                grid,
            })
            .collect();
        let mut finalizer = SeamFinalizer::new(tiles, vec![[0, 1]]);
        assert!(finalizer.neighbors.iter().all(Vec::is_empty));
        finalizer.step(1);
        assert_eq!(finalizer.neighbors, vec![vec![0, 1], vec![0, 1], vec![]]);
        let mut bake = finalizer.finish().unwrap();
        assert!(bake.step(usize::MAX).unwrap());
        assert_eq!(bake.finish().unwrap().len(), 2);
    }

    #[test]
    fn cached_membership_matches_each_sample_at_uneven_junctions() {
        for rotate in [false, true] {
            let specs = [([0, 0], [3, 9]), ([2, 0], [3, 5]), ([2, 4], [3, 5])];
            let tiles = specs
                .into_iter()
                .enumerate()
                .map(|(id, (mut grid, mut size))| {
                    if rotate {
                        grid.swap(0, 1);
                        size.swap(0, 1);
                    }
                    BakeTile {
                        id: id as u64,
                        grid,
                        field: crate::HeightField::flat(size[0], size[1], 1., 0.)
                            .unwrap()
                            .height_snapshot(),
                    }
                })
                .collect();
            let mut finalizer = SeamFinalizer::new(tiles, vec![[0, 1], [0, 2], [1, 2]]);
            finalizer.step(usize::MAX);
            let mut bake = finalizer.finish().unwrap();
            while bake.remaining_samples() > 0 {
                let segment = &bake.segments[bake.segment];
                let x = segment.start[0] + (bake.offset % segment.width) as i64;
                let z = segment.start[1] + (bake.offset / segment.width) as i64;
                let expected: Vec<_> = bake.neighbors[segment.pair[0]]
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let tile = &bake.tiles[i];
                        let (w, d, _) = tile.field.dimensions();
                        x >= tile.grid[0]
                            && x < tile.grid[0] + w as i64
                            && z >= tile.grid[1]
                            && z < tile.grid[1] + d as i64
                    })
                    .collect();
                bake.step(1).unwrap();
                assert_eq!(bake.run_members, expected);
            }
        }
    }

    #[test]
    #[ignore = "synthetic uneven terrain membership benchmark"]
    fn benchmark_cached_seam_membership_runs() {
        use std::{hint::black_box, time::Instant};
        let large = crate::HeightField::flat(3, 257, 1., 0.).unwrap();
        let small = crate::HeightField::flat(3, 17, 1., 0.).unwrap();
        let mut tiles = vec![BakeTile {
            id: 0,
            grid: [0, 0],
            field: large.height_snapshot(),
        }];
        for i in 0..16 {
            tiles.push(BakeTile {
                id: i + 1,
                grid: [2, i as i64 * 16],
                field: small.height_snapshot(),
            });
        }
        let mut pairs: Vec<_> = (1..=16).map(|i| [0, i]).collect();
        pairs.extend((1..16).map(|i| [i, i + 1]));
        pairs.sort_unstable();
        let mut finalizer = SeamFinalizer::new(tiles, pairs);
        finalizer.step(usize::MAX);
        let mut bake = finalizer.finish().unwrap();
        let start = Instant::now();
        let mut baseline = 0usize;
        for segment in &bake.segments {
            for offset in 0..segment.count {
                let x = segment.start[0] + (offset % segment.width) as i64;
                let z = segment.start[1] + (offset / segment.width) as i64;
                baseline += bake.neighbors[segment.pair[0]]
                    .iter()
                    .filter(|&&i| {
                        let tile = &bake.tiles[i];
                        let (w, d, _) = tile.field.dimensions();
                        x >= tile.grid[0]
                            && x < tile.grid[0] + w as i64
                            && z >= tile.grid[1]
                            && z < tile.grid[1] + d as i64
                    })
                    .count();
            }
        }
        let baseline_time = start.elapsed();
        let start = Instant::now();
        let mut cached = 0usize;
        for index in 0..bake.segments.len() {
            bake.segment = index;
            bake.run_end = 0;
            for offset in 0..bake.segments[index].count {
                bake.offset = offset;
                let segment = &bake.segments[index];
                let x = segment.start[0] + (offset % segment.width) as i64;
                let z = segment.start[1] + (offset / segment.width) as i64;
                if offset >= bake.run_end {
                    bake.update_member_run(x, z);
                }
                cached += black_box(bake.run_members.len());
            }
        }
        assert_eq!(cached, baseline);
        eprintln!(
            "16 strips, membership scan={baseline_time:?}, cached runs={:?}",
            start.elapsed()
        );
    }

    #[test]
    fn budgeted_seam_setup_matches_complete_validation() {
        let mut bytes = b"P5\n7 7\n255\n".to_vec();
        bytes.extend(0..49);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        assert!(TerrainSeamSetup::from_assets(&selected)
            .unwrap()
            .finish()
            .is_err());
        for budget in [1, 7, usize::MAX] {
            let mut setup = TerrainSeamSetup::from_assets(&selected).unwrap();
            assert!(setup.finalize_step(budget).is_err());
            // A 3 by 3 grid has 12 edge and 8 corner contacts.
            assert_eq!(setup.remaining_pairs(), 20);
            assert!(!setup.step(0).unwrap());
            while !setup.step(budget).unwrap() {}
            assert_eq!(setup.remaining_pairs(), 0);
            let mut pairs = setup.remaining_finalize_pairs();
            assert!(!setup.finalize_step(0).unwrap());
            loop {
                let complete = setup.finalize_step(budget).unwrap();
                let left = setup.remaining_finalize_pairs();
                assert!(pairs - left <= budget);
                pairs = left;
                if complete {
                    break;
                }
            }
            let mut bake = setup.finish().unwrap();
            bake.step(usize::MAX).unwrap();
            assert_eq!(
                bake.finish().unwrap(),
                scene.terrain_seam_normals(&ids).unwrap()
            );
        }
        let second = scene.objects.iter_mut().find(|o| o.id == ids[1]).unwrap();
        second.transform.position[0] -= 1.;
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let mut setup = TerrainSeamSetup::from_assets(&selected).unwrap();
        assert!(setup.step(usize::MAX).is_err());
        assert!(TerrainSeamBake::from_assets(&selected).is_err());
    }

    #[test]
    fn large_terrain_selection_discovers_only_touching_pairs() {
        let mut bytes = b"P5\n35 35\n255\n".to_vec();
        bytes.extend((0..35 * 35).map(|i| ((i / 35 + i % 35) % 255) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        assert_eq!(ids.len(), 289);
        assert_eq!(scene.terrain_seam_groups(&ids).unwrap(), vec![ids.clone()]);
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let mut setup = TerrainSeamSetup::begin_from_assets(&selected).unwrap();
        while !setup.alignment_step(31).unwrap() {}
        // 272 horizontal, 272 vertical and 512 diagonal contacts.
        assert_eq!(setup.remaining_pairs(), 1056);
        while !setup.step(37).unwrap() {}
        while !setup.finalize_step(29).unwrap() {}
        let mut bake = setup.finish().unwrap();
        while !bake.step(41).unwrap() {}
        let normals = bake.finish().unwrap();
        assert_eq!(normals.len(), ids.len());
        assert_eq!(normals, scene.terrain_seam_normals(&ids).unwrap());
    }

    #[test]
    fn incomplete_seam_finalization_cannot_publish() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let mut setup = TerrainSeamSetup::from_assets(&selected).unwrap();
        assert!(setup.step(usize::MAX).unwrap());
        assert!(!setup.finalize_step(1).unwrap());
        assert!(setup.finish().is_err());
    }

    #[test]
    fn budgeted_alignment_matches_synchronous_layout_and_rejects_invalid_inputs() {
        let mut bytes = b"P5\n7 7\n255\n".to_vec();
        bytes.extend(0..49);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .rev()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        for budget in [1, 5, usize::MAX] {
            let mut setup = TerrainSeamSetup::begin_from_assets(&selected).unwrap();
            assert_eq!(setup.remaining_alignment_tiles(), ids.len() * 4);
            assert!(!setup.alignment_step(0).unwrap());
            assert!(setup.step(1).is_err());
            while setup.remaining_alignment_tiles() != 0 {
                let (_, used) = setup.alignment_step_with_work(budget).unwrap();
                assert!(used <= budget);
            }
            setup.step(usize::MAX).unwrap();
            let mut bake = setup.finish().unwrap();
            bake.step(usize::MAX).unwrap();
            assert_eq!(
                bake.finish().unwrap(),
                scene.terrain_seam_normals(&ids).unwrap()
            );
        }
        assert!(TerrainSeamSetup::begin_from_assets(&selected)
            .unwrap()
            .finish()
            .is_err());
        let mut pending_pairs = TerrainSeamSetup::begin_from_assets(&selected).unwrap();
        assert!(!pending_pairs.alignment_step(ids.len() * 2).unwrap());
        assert_eq!(pending_pairs.remaining_alignment_tiles(), ids.len() * 2);
        assert!(pending_pairs.step(1).is_err());
        assert!(pending_pairs.finalize_step(1).is_err());
        assert!(pending_pairs.finish().is_err());
        let mut invalid = selected[0].0.clone();
        invalid.transform.position[0] += 0.25;
        let mut misaligned = selected.clone();
        misaligned[0].0 = &invalid;
        let mut setup = TerrainSeamSetup::begin_from_assets(&misaligned).unwrap();
        assert!(setup.alignment_step(usize::MAX).is_err());
        assert!(setup.alignment_step(usize::MAX).is_err());
        assert!(setup.finish().is_err());
        let mut duplicate = selected.clone();
        duplicate[1] = duplicate[0];
        let mut setup = TerrainSeamSetup::begin_from_assets(&duplicate).unwrap();
        assert!(setup.alignment_step(usize::MAX).is_err());
    }

    #[test]
    fn seam_capture_requires_all_tiles_before_alignment() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        assert!(TerrainSeamSetup::begin_capture(0).is_err());
        let mut setup = TerrainSeamSetup::begin_capture(selected.len()).unwrap();
        for &(object, asset) in &selected {
            assert!(setup.alignment_step(1).is_err());
            setup.capture_tile(object, asset).unwrap();
        }
        assert_eq!(setup.remaining_capture_tiles(), 0);
        assert!(setup.capture_tile(selected[0].0, selected[0].1).is_err());
        while !setup.alignment_step(1).unwrap() {}
        setup.step(usize::MAX).unwrap();
        let mut bake = setup.finish().unwrap();
        bake.step(usize::MAX).unwrap();
        assert_eq!(
            bake.finish().unwrap(),
            scene.terrain_seam_normals(&ids).unwrap()
        );
    }

    #[test]
    #[ignore = "synthetic shuffled alignment ordering benchmark"]
    fn benchmark_shuffled_alignment_ordering() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let selected: Vec<_> = (0..ids.len())
            .map(|i| {
                let id = ids[(i * 73) % ids.len()];
                let object = scene.objects.iter().find(|o| o.id == id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let mut total = Duration::ZERO;
        let mut last = Vec::new();
        for _ in 0..1000 {
            let mut setup = TerrainSeamSetup::begin_from_assets(&selected).unwrap();
            let start = Instant::now();
            setup.alignment_step(selected.len() - 1).unwrap();
            let before = start.elapsed();
            let start = Instant::now();
            setup.alignment_step(1).unwrap();
            let final_validation = start.elapsed();
            let start = Instant::now();
            setup.alignment_step(usize::MAX).unwrap();
            total += before + final_validation + start.elapsed();
            last.push(final_validation);
            black_box(setup);
        }
        last.sort_unstable();
        eprintln!("256 shuffled tiles, 1,000 alignments: total={total:?}, last validation p95={:?}, peak={:?}",
            last[950], last.last().unwrap());
    }

    #[test]
    fn shared_normal_publication_is_budgeted_and_atomic() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        bake.step(usize::MAX).unwrap();
        let expected = bake.finish_shared().unwrap();
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        bake.step(usize::MAX).unwrap();
        assert!(bake.into_shared_publisher().unwrap().finish().is_err());
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        bake.step(usize::MAX).unwrap();
        let mut publisher = bake.into_shared_publisher().unwrap();
        assert!(!publisher.step(0));
        while !publisher.step(1) {}
        assert_eq!(publisher.finish().unwrap(), expected);
    }

    #[test]
    #[ignore = "synthetic shared normal publication benchmark"]
    fn benchmark_budgeted_shared_normal_publication() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        for budgeted in [false, true] {
            let mut total = Duration::ZERO;
            let mut operations = Vec::new();
            for _ in 0..100 {
                let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
                bake.step(usize::MAX).unwrap();
                let sets = if budgeted {
                    let start = Instant::now();
                    let mut publisher = bake.into_shared_publisher().unwrap();
                    let elapsed = start.elapsed();
                    total += elapsed;
                    operations.push(elapsed);
                    loop {
                        let start = Instant::now();
                        let done = publisher.step(16);
                        let elapsed = start.elapsed();
                        total += elapsed;
                        operations.push(elapsed);
                        if done {
                            break;
                        }
                    }
                    publisher.finish().unwrap()
                } else {
                    let start = Instant::now();
                    let sets = bake.finish_shared().unwrap();
                    let elapsed = start.elapsed();
                    total += elapsed;
                    operations.push(elapsed);
                    sets
                };
                black_box(sets);
            }
            operations.sort_unstable();
            eprintln!(
                "256 tiles, 100 publications, budgeted={budgeted}: total={total:?}, p95={:?}, peak={:?}",
                operations[operations.len() * 95 / 100],
                operations.last().unwrap()
            );
        }
    }

    #[test]
    #[ignore = "synthetic seam alignment benchmark"]
    fn benchmark_budgeted_seam_alignment() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        for mode in ["synchronous", "eager_capture", "budgeted_capture"] {
            let mut total = Duration::ZERO;
            let mut operations = Vec::new();
            for _ in 0..100 {
                let start = Instant::now();
                let mut setup = match mode {
                    "synchronous" => TerrainSeamSetup::from_assets(&selected).unwrap(),
                    "eager_capture" => TerrainSeamSetup::begin_from_assets(&selected).unwrap(),
                    _ => TerrainSeamSetup::begin_capture(selected.len()).unwrap(),
                };
                let elapsed = start.elapsed();
                total += elapsed;
                operations.push(elapsed);
                if mode == "budgeted_capture" {
                    for chunk in selected.chunks(16) {
                        let start = Instant::now();
                        for &(object, asset) in chunk {
                            setup.capture_tile(object, asset).unwrap();
                        }
                        let elapsed = start.elapsed();
                        total += elapsed;
                        operations.push(elapsed);
                    }
                }
                if mode != "synchronous" {
                    loop {
                        let start = Instant::now();
                        let done = setup.alignment_step(16).unwrap();
                        let elapsed = start.elapsed();
                        total += elapsed;
                        operations.push(elapsed);
                        if done {
                            break;
                        }
                    }
                }
                black_box(setup);
            }
            operations.sort_unstable();
            eprintln!("256 tiles, 100 alignments, mode={mode}: total={total:?}, p95 operation={:?}, peak={:?}",
                operations[operations.len() * 95 / 100], operations.last().unwrap());
        }
    }

    #[test]
    #[ignore = "synthetic seam finalization benchmark"]
    fn benchmark_budgeted_seam_finalization() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        for budgeted in [false, true] {
            let mut total = Duration::ZERO;
            let mut peak = Duration::ZERO;
            let mut operations = Vec::new();
            let mut initialization = Vec::new();
            for _ in 0..100 {
                let mut setup = TerrainSeamSetup::from_assets(&selected).unwrap();
                setup.step(usize::MAX).unwrap();
                if budgeted {
                    let start = Instant::now();
                    setup.finalize_step(0).unwrap();
                    let elapsed = start.elapsed();
                    total += elapsed;
                    peak = peak.max(elapsed);
                    operations.push(elapsed);
                    initialization.push(elapsed);
                    loop {
                        let start = Instant::now();
                        let complete = setup.finalize_step(32).unwrap();
                        let elapsed = start.elapsed();
                        total += elapsed;
                        peak = peak.max(elapsed);
                        operations.push(elapsed);
                        if complete {
                            break;
                        }
                    }
                }
                let start = Instant::now();
                let bake = setup.finish().unwrap();
                let elapsed = start.elapsed();
                total += elapsed;
                peak = peak.max(elapsed);
                operations.push(elapsed);
                black_box(bake);
            }
            operations.sort_unstable();
            initialization.sort_unstable();
            eprintln!(
                "256 tiles, 100 finalizations, budgeted={budgeted}: total={total:?}, p95 operation={:?}, p95 init={:?}, peak={peak:?}",
                operations[operations.len() * 95 / 100],
                initialization.get(initialization.len() * 95 / 100)
            );
        }
    }

    #[test]
    #[ignore = "synthetic budgeted seam setup benchmark"]
    fn benchmark_budgeted_seam_setup() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let start = Instant::now();
        black_box(TerrainSeamBake::from_assets(&selected).unwrap());
        let synchronous = start.elapsed();
        let start = Instant::now();
        let mut setup = TerrainSeamSetup::from_assets(&selected).unwrap();
        let initial = start.elapsed();
        let mut peak = Duration::ZERO;
        let mut steps = 0;
        loop {
            let step = Instant::now();
            let done = setup.step(128).unwrap();
            peak = peak.max(step.elapsed());
            steps += 1;
            if done {
                break;
            }
        }
        let finish = Instant::now();
        black_box(setup.finish().unwrap());
        eprintln!("256 tiles, synchronous={synchronous:?}, initial={initial:?}, {steps} steps peak={peak:?}, finish={:?}, total={:?}", finish.elapsed(), start.elapsed());
    }

    #[test]
    fn resolved_asset_bakes_match_scene_bakes_and_validate_bindings() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend(0..25);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        let mut bake = TerrainSeamBake::from_assets(&selected).unwrap();
        bake.step(usize::MAX).unwrap();
        assert_eq!(
            bake.finish().unwrap(),
            scene.terrain_seam_normals(&ids).unwrap()
        );
        assert!(TerrainSeamBake::from_assets(&[selected[0], selected[0]]).is_err());
        assert!(TerrainSeamBake::from_assets(&[(selected[0].0, selected[1].1)]).is_err());
        assert!(TerrainSeamBake::from_assets(&[]).is_err());
    }

    #[test]
    #[ignore = "synthetic resolved terrain layout benchmark"]
    fn benchmark_resolved_seam_layout() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n33 33\n255\n".to_vec();
        bytes.extend((0..33 * 33).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let template = scene.objects[0].clone();
        scene.objects.splice(
            0..0,
            (0..50_000).map(|i| {
                let mut object = template.clone();
                object.id = 1_000_000 + i;
                object
            }),
        );
        let selected: Vec<_> = ids
            .iter()
            .map(|id| {
                let object = scene.objects.iter().find(|o| o.id == *id).unwrap();
                let asset = scene
                    .terrains
                    .iter()
                    .find(|t| Some(t.mesh) == object.mesh)
                    .unwrap();
                (object, asset)
            })
            .collect();
        for resolved in [false, true] {
            let start = Instant::now();
            for _ in 0..100 {
                if resolved {
                    black_box(TerrainSeamBake::from_assets(&selected).unwrap());
                } else {
                    black_box(TerrainSeamBake::new(&scene, &ids).unwrap());
                }
            }
            eprintln!(
                "50,000 unrelated objects, 100 setups, resolved={resolved}: {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn shared_bake_matches_validated_owned_normals() {
        let mut bytes = b"P5\n7 7\n255\n".to_vec();
        bytes.extend(0..49);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        assert!(TerrainSeamBake::new(&scene, &ids)
            .unwrap()
            .finish_shared()
            .is_err());
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        bake.step(usize::MAX).unwrap();
        let shared = bake.finish_shared().unwrap();
        let owned = scene.terrain_seam_normals(&ids).unwrap();
        for (&id, set) in &shared {
            let [width, depth] = set.dimensions();
            let validated = TerrainEdgeNormalSet::new(width, depth, owned[&id].clone()).unwrap();
            assert_eq!(set, &validated);
            assert!(set.shares_storage(&set.clone()));
        }
        assert_eq!(shared.len(), owned.len());
    }

    #[test]
    fn incremental_seams_match_reference_for_edges_corners_and_partial_edges() {
        for flat in [false, true] {
            let mut bytes = b"P5\n7 7\n255\n".to_vec();
            bytes.extend((0..49).map(|i| if flat { 0 } else { (i * 5) as u8 }));
            let map = crate::TiledHeightmap::decode(&bytes).unwrap();
            let mut scene = crate::Scene::default();
            let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
            let selected = if flat {
                scene.objects[1].transform.position[2] += 1.;
                vec![ids[3], ids[1], ids[0]]
            } else {
                ids
            };
            let expected = scene.terrain_seam_normals_reference(&selected).unwrap();
            for budget in [1, 7, usize::MAX] {
                let mut bake = TerrainSeamBake::new(&scene, &selected).unwrap();
                let total = bake.remaining_samples();
                assert!(!bake.step(0).unwrap());
                assert_eq!(bake.remaining_samples(), total);
                while !bake.step(budget).unwrap() {}
                assert_eq!(bake.remaining_samples(), 0);
                assert_eq!(bake.finish().unwrap(), expected);
            }
            assert_eq!(scene.terrain_seam_normals(&selected).unwrap(), expected);
        }
    }

    #[test]
    fn seam_bake_rejects_mismatches_and_incomplete_results() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        assert!(TerrainSeamBake::new(&scene, &ids)
            .unwrap()
            .finish()
            .is_err());
        scene.objects[1].transform.position[2] += 1.;
        assert!(scene.terrain_seam_normals_reference(&ids).is_err());
        assert!(scene.terrain_seam_normals(&ids).is_err());
    }

    #[test]
    #[ignore = "synthetic large seam group benchmark"]
    fn benchmark_incremental_seam_samples() {
        use std::time::{Duration, Instant};
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| (i % 251) as u8));
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 17).unwrap();
        let start = Instant::now();
        let expected = scene.terrain_seam_normals_reference(&ids).unwrap();
        let reference = start.elapsed();
        let start = Instant::now();
        let mut bake = TerrainSeamBake::new(&scene, &ids).unwrap();
        let setup = start.elapsed();
        let mut peak = Duration::ZERO;
        let start = Instant::now();
        while bake.remaining_samples() > 0 {
            let step = Instant::now();
            bake.step(128).unwrap();
            peak = peak.max(step.elapsed());
        }
        assert_eq!(bake.finish().unwrap(), expected);
        eprintln!("{} tiles, reference={reference:?}, setup={setup:?}, step peak={peak:?}, steps total={:?}", ids.len(), start.elapsed());
    }

    #[test]
    fn shared_normals_match_a_single_heightfield() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        for z in 0..3 {
            for x in 0..5 {
                bytes.push((x * x * 5 + z * z * 3) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let whole = map.tiles(5).unwrap().remove(0).field.to_mesh().unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let normals = scene.terrain_seam_normals(&ids).unwrap();
        let mut reversed = ids.clone();
        reversed.reverse();
        assert_eq!(normals, scene.terrain_seam_normals(&reversed).unwrap());
        for z in 0..3 {
            let a = normals[&ids[0]][&[2, z]];
            let b = normals[&ids[1]][&[0, z]];
            assert_eq!(a, b);
            let expected = whole.vertex_normals()[z * 5 + 2];
            for axis in 0..3 {
                assert!((a[axis] - expected[axis]).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn shared_corner_normals_include_both_axes() {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        for z in 0..5 {
            for x in 0..5 {
                bytes.push((x * x * 4 + z * z * 3) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let whole = map.tiles(5).unwrap().remove(0).field.to_mesh().unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let normals = scene.terrain_seam_normals(&ids).unwrap();
        let expected = whole.vertex_normals()[2 * 5 + 2];
        for (&id, point) in ids.iter().zip([[2, 2], [0, 2], [2, 0], [0, 0]]) {
            let actual = normals[&id][&point];
            for axis in 0..3 {
                assert!((actual[axis] - expected[axis]).abs() < 0.00001);
            }
        }
    }
}
