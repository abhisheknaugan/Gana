//! Inspect and repair height samples shared by aligned terrain objects.
use super::HeightField;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[path = "terrain_seam_erosion.rs"]
mod erosion;
#[path = "terrain_seam_normals.rs"]
mod normals;
#[path = "terrain_seam_paint.rs"]
mod paint;
#[path = "terrain_seam_sculpt.rs"]
mod sculpt;
pub use erosion::TerrainErosionResult;
pub use normals::{
    TerrainEdgeNormalSet, TerrainEdgeNormals, TerrainSeamBake, TerrainSeamNormalSets,
    TerrainSeamNormals, TerrainSeamPublisher, TerrainSeamSetup,
};
pub use paint::{TerrainPaintResult, TerrainPaintSeamReport};
pub use sculpt::TerrainSculptResult;

/// How to resolve different heights at the same grid sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainSeamPolicy {
    Average,
    LowestObjectId,
}

#[derive(Debug, Default, PartialEq)]
pub struct TerrainSeamReport {
    /// Distinct positions shared by two or more selected objects.
    pub shared_samples: usize,
    pub mismatched_samples: usize,
    pub max_height_difference: f32,
    pub affected_objects: Vec<u64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct TerrainStitchResult {
    pub before: TerrainSeamReport,
    pub changed_objects: Vec<u64>,
    /// Previous mesh IDs remain in the scene for other references and undo.
    pub previous_meshes: Vec<u64>,
    /// Unreferenced old meshes removed only when cleanup was explicitly requested.
    pub removed_meshes: Vec<u64>,
}

struct Tile<'a> {
    id: u64,
    field: &'a HeightField,
    origin: [f64; 2],
    grid: [i64; 2],
}

struct TilePlacement {
    id: u64,
    mesh: Option<u64>,
    asset_mesh: u64,
    parent: Option<u64>,
    transform: crate::Transform,
}

impl TilePlacement {
    fn new(object: &crate::SceneObject, terrain: &crate::TerrainAsset) -> Self {
        Self {
            id: object.id,
            mesh: object.mesh,
            asset_mesh: terrain.mesh,
            parent: object.parent,
            transform: object.transform.clone(),
        }
    }

    fn origin(&self, dimensions: (usize, usize, f32)) -> Result<[f64; 2], String> {
        if self.mesh != Some(self.asset_mesh) {
            return Err("Object is not terrain".into());
        }
        let transform = &self.transform;
        if self.parent.is_some()
            || transform.rotation != [0.0; 3]
            || transform.scale != [1.0; 3]
            || transform.position[1] != 0.0
            || !transform.position.iter().all(|v| v.is_finite())
        {
            return Err(
                "Terrain seams require unparented, unrotated, unit-scale objects at Y=0".into(),
            );
        }
        let (width, depth, step) = dimensions;
        Ok([
            f64::from(transform.position[0]) - (width - 1) as f64 * f64::from(step) * 0.5,
            f64::from(transform.position[2]) - (depth - 1) as f64 * f64::from(step) * 0.5,
        ])
    }
}

fn grid_from_origin(origin: [f64; 2], minimum: [f64; 2], step: f64) -> Result<[i64; 2], String> {
    let mut grid = [0; 2];
    for axis in 0..2 {
        let coordinate = (origin[axis] - minimum[axis]) / step;
        if !coordinate.is_finite()
            || coordinate > 1_000_000_000.0
            || (coordinate - coordinate.round()).abs() > 0.001
        {
            return Err("Terrain objects do not align to a common sample grid".into());
        }
        grid[axis] = coordinate.round() as i64;
    }
    Ok(grid)
}

fn layout<'a>(scene: &'a crate::Scene, ids: &[u64]) -> Result<Vec<Tile<'a>>, String> {
    layout_with_pairs(scene, ids).map(|(tiles, _)| tiles)
}

type TileBounds = ([i64; 2], [i64; 2]);

fn intersects(a: TileBounds, b: TileBounds) -> bool {
    (0..2).all(|axis| a.0[axis] <= b.1[axis] && b.0[axis] <= a.1[axis])
}

// A compressed spatial radix tree can be built one tile at a time. Its depth
// is bounded by the key width, including for coincident tile centers.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SpatialKey {
    center: u128,
    index: usize,
}

impl SpatialKey {
    fn new(bounds: TileBounds, index: usize) -> Self {
        let center: [u64; 2] = std::array::from_fn(|axis| {
            let midpoint = (i128::from(bounds.0[axis]) + i128::from(bounds.1[axis])).div_euclid(2);
            (midpoint as i64 as u64) ^ (1 << 63)
        });
        fn spread(value: u64) -> u128 {
            let mut x = u128::from(value);
            x = (x | (x << 32)) & 0x00000000ffffffff00000000ffffffff;
            x = (x | (x << 16)) & 0x0000ffff0000ffff0000ffff0000ffff;
            x = (x | (x << 8)) & 0x00ff00ff00ff00ff00ff00ff00ff00ff;
            x = (x | (x << 4)) & 0x0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f;
            x = (x | (x << 2)) & 0x33333333333333333333333333333333;
            (x | (x << 1)) & 0x55555555555555555555555555555555
        }
        let spatial = spread(center[0]) | (spread(center[1]) << 1);
        Self {
            center: spatial,
            index,
        }
    }

    fn differing_bit(self, other: Self) -> Option<u32> {
        let spatial = self.center ^ other.center;
        if spatial != 0 {
            Some(usize::BITS + 127 - spatial.leading_zeros())
        } else {
            let index = self.index ^ other.index;
            (index != 0).then(|| usize::BITS - 1 - index.leading_zeros())
        }
    }

    fn bit(self, bit: u32) -> usize {
        if bit >= usize::BITS {
            ((self.center >> (bit - usize::BITS)) & 1) as usize
        } else {
            (self.index >> bit) & 1
        }
    }
}

struct BoundsNode {
    bounds: TileBounds,
    key: SpatialKey,
    max_index: usize,
    branch: Option<(u32, [usize; 2])>,
}

struct BoundsTree {
    nodes: Vec<BoundsNode>,
    root: Option<usize>,
}

impl BoundsTree {
    fn insert(&mut self, bounds: TileBounds, index: usize) {
        let key = SpatialKey::new(bounds, index);
        let leaf = self.nodes.len();
        self.nodes.push(BoundsNode {
            bounds,
            key,
            max_index: index,
            branch: None,
        });
        self.root = Some(match self.root {
            None => leaf,
            Some(root) => self.insert_at(root, leaf),
        });
    }

    fn insert_at(&mut self, node: usize, leaf: usize) -> usize {
        let key = self.nodes[leaf].key;
        let difference = key.differing_bit(self.nodes[node].key).unwrap();
        if let Some((bit, mut children)) = self.nodes[node].branch {
            if difference <= bit {
                let side = key.bit(bit);
                children[side] = self.insert_at(children[side], leaf);
                self.nodes[node].branch = Some((bit, children));
                self.nodes[node].bounds = Self::union(
                    self.nodes[children[0]].bounds,
                    self.nodes[children[1]].bounds,
                );
                self.nodes[node].max_index = self.nodes[children[0]]
                    .max_index
                    .max(self.nodes[children[1]].max_index);
                return node;
            }
        }
        let side = key.bit(difference);
        let mut children = [node; 2];
        children[side] = leaf;
        let parent = self.nodes.len();
        self.nodes.push(BoundsNode {
            bounds: Self::union(self.nodes[node].bounds, self.nodes[leaf].bounds),
            key: self.nodes[node].key,
            max_index: self.nodes[node].max_index.max(self.nodes[leaf].max_index),
            branch: Some((difference, children)),
        });
        parent
    }

    fn union(a: TileBounds, b: TileBounds) -> TileBounds {
        (
            std::array::from_fn(|i| a.0[i].min(b.0[i])),
            std::array::from_fn(|i| a.1[i].max(b.1[i])),
        )
    }
}

/// Find touching tiles, including shared edges and corners, in stable order.
fn touching_pairs(bounds: &[TileBounds]) -> Vec<[usize; 2]> {
    let mut pairs = Vec::new();
    TouchingPairsWork::new(bounds).step(bounds, usize::MAX, &mut pairs);
    pairs
}

/// Query tiles against the tree with resumable traversal and ordered output.
struct TouchingPairsWork {
    tree: BoundsTree,
    built: usize,
    next: usize,
    query: Option<PairQuery>,
}

struct PairQuery {
    stack: Vec<usize>,
    matches: BTreeSet<usize>,
}

impl TouchingPairsWork {
    fn new(bounds: &[TileBounds]) -> Self {
        Self {
            tree: BoundsTree {
                nodes: Vec::with_capacity(bounds.len().saturating_mul(2).saturating_sub(1)),
                root: None,
            },
            built: 0,
            next: 0,
            query: None,
        }
    }

    fn remaining(&self, bounds: &[TileBounds]) -> usize {
        (bounds.len() - self.built) + (bounds.len() - self.next)
    }

    fn step(&mut self, bounds: &[TileBounds], budget: usize, pairs: &mut Vec<[usize; 2]>) -> bool {
        self.step_with_work(bounds, budget, pairs).0
    }

    // One unit inserts a tile, visits a tree node, or emits a pair.
    fn step_with_work(
        &mut self,
        bounds: &[TileBounds],
        budget: usize,
        pairs: &mut Vec<[usize; 2]>,
    ) -> (bool, usize) {
        let mut used = 0;
        let build_end = self.built + budget.min(bounds.len() - self.built);
        for (index, &tile) in bounds.iter().enumerate().take(build_end).skip(self.built) {
            self.tree.insert(tile, index);
        }
        used += build_end - self.built;
        self.built = build_end;
        if self.built != bounds.len() {
            return (false, used);
        }
        while self.next < bounds.len() {
            let query = self.query.get_or_insert_with(|| PairQuery {
                stack: vec![self.tree.root.unwrap()],
                matches: BTreeSet::new(),
            });
            if query.stack.is_empty() && query.matches.is_empty() {
                self.query = None;
                self.next += 1;
                continue;
            }
            if used == budget {
                break;
            }
            if let Some(index) = query.stack.pop() {
                let node = &self.tree.nodes[index];
                if node.max_index > self.next && intersects(node.bounds, bounds[self.next]) {
                    if let Some((_, children)) = node.branch {
                        query.stack.extend(children);
                    } else if node.key.index > self.next {
                        query.matches.insert(node.key.index);
                    }
                }
            } else if let Some(index) = query.matches.pop_first() {
                pairs.push([self.next, index]);
            }
            used += 1;
        }
        (self.next == bounds.len(), used)
    }
}

fn layout_with_pairs<'a>(
    scene: &'a crate::Scene,
    ids: &[u64],
) -> Result<(Vec<Tile<'a>>, Vec<[usize; 2]>), String> {
    if ids.is_empty() {
        return Err("Select at least one terrain object".into());
    }
    // Resolve the selection in one scene scan even when the scene contains many
    // unrelated objects. Keep the first match, as with Scene::terrain.
    let wanted: HashSet<_> = ids.iter().copied().collect();
    let mut objects = HashMap::with_capacity(wanted.len());
    for object in &scene.objects {
        if wanted.contains(&object.id) {
            objects.entry(object.id).or_insert(object);
            if objects.len() == wanted.len() {
                break;
            }
        }
    }
    let mut fields = HashMap::with_capacity(scene.terrains.len());
    for terrain in &scene.terrains {
        fields.entry(terrain.mesh).or_insert(terrain);
    }
    let selected = ids
        .iter()
        .map(|id| {
            let object = objects.get(id).copied().ok_or("Unknown terrain object")?;
            let terrain = object
                .mesh
                .and_then(|mesh| fields.get(&mesh).copied())
                .ok_or("Object is not terrain")?;
            Ok((object, terrain))
        })
        .collect::<Result<Vec<_>, String>>()?;
    layout_from_assets(&selected)
}

fn layout_from_assets<'a>(
    selected: &[(&'a crate::SceneObject, &'a crate::TerrainAsset)],
) -> Result<(Vec<Tile<'a>>, Vec<[usize; 2]>), String> {
    let tiles = aligned_tiles_from_assets(selected)?;
    let bounds = tile_bounds(&tiles);
    let pairs = touching_pairs(&bounds);
    for &[a, b] in &pairs {
        validate_pair(&bounds, a, b)?;
    }
    Ok((tiles, pairs))
}

fn aligned_tiles_from_assets<'a>(
    selected: &[(&'a crate::SceneObject, &'a crate::TerrainAsset)],
) -> Result<Vec<Tile<'a>>, String> {
    if selected.is_empty() {
        return Err("Select at least one terrain object".into());
    }
    let mut unique = BTreeSet::new();
    let mut tiles = Vec::with_capacity(selected.len());
    let mut spacing = None;
    let mut minimum = [f64::INFINITY; 2];
    for &(object, terrain) in selected {
        let id = object.id;
        if !unique.insert(id) {
            return Err("Duplicate terrain object".into());
        }
        let field = &terrain.field;
        let dimensions = field.dimensions();
        let step = dimensions.2;
        let origin = TilePlacement::new(object, terrain).origin(dimensions)?;
        if spacing.is_some_and(|s| s != step) {
            return Err("Terrain spacing differs".into());
        }
        spacing = Some(step);
        for axis in 0..2 {
            minimum[axis] = minimum[axis].min(origin[axis]);
        }
        tiles.push(Tile {
            id,
            field,
            origin,
            grid: [0; 2],
        });
    }
    let step = f64::from(spacing.unwrap());
    tiles.sort_by_key(|tile| tile.id);
    for tile in &mut tiles {
        tile.grid = grid_from_origin(tile.origin, minimum, step)?;
    }
    Ok(tiles)
}

fn tile_bounds(tiles: &[Tile<'_>]) -> Vec<([i64; 2], [i64; 2])> {
    tiles
        .iter()
        .map(|tile| {
            let (width, depth, _) = tile.field.dimensions();
            (
                tile.grid,
                [
                    tile.grid[0] + (width - 1) as i64,
                    tile.grid[1] + (depth - 1) as i64,
                ],
            )
        })
        .collect()
}

fn validate_pair(bounds: &[([i64; 2], [i64; 2])], a: usize, b: usize) -> Result<(), String> {
    // Shared edges and corners are allowed. Overlapping interiors are ambiguous.
    if (0..2)
        .all(|axis| bounds[a].0[axis] < bounds[b].1[axis] && bounds[b].0[axis] < bounds[a].1[axis])
    {
        return Err("Terrain objects overlap in their interiors".into());
    }
    Ok(())
}

type Boundary = BTreeMap<(i64, i64), Vec<(usize, usize)>>;

fn boundaries(tiles: &[Tile<'_>]) -> Boundary {
    let mut points = BTreeMap::<_, Vec<_>>::new();
    for (index, tile) in tiles.iter().enumerate() {
        let (width, depth, _) = tile.field.dimensions();
        let mut add = |x: usize, z: usize| {
            points
                .entry((tile.grid[0] + x as i64, tile.grid[1] + z as i64))
                .or_default()
                .push((index, z * width + x));
        };
        for x in 0..width {
            add(x, 0);
            add(x, depth - 1);
        }
        for z in 1..depth - 1 {
            add(0, z);
            add(width - 1, z);
        }
    }
    points.retain(|_, members| members.len() > 1);
    points
}

fn report(tiles: &[Tile<'_>], points: &Boundary) -> TerrainSeamReport {
    let mut result = TerrainSeamReport {
        shared_samples: points.len(),
        ..Default::default()
    };
    let mut affected = BTreeSet::new();
    for members in points.values() {
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        for &(tile, sample) in members {
            let height = tiles[tile].field.heights()[sample];
            min = min.min(height);
            max = max.max(height);
        }
        if max != min {
            result.mismatched_samples += 1;
            result.max_height_difference = result.max_height_difference.max(max - min);
            for &(tile, _) in members {
                affected.insert(tiles[tile].id);
            }
        }
    }
    result.affected_objects = affected.into_iter().collect();
    result
}

fn seam_heights_match(tiles: &[Tile<'_>], pairs: &[[usize; 2]]) -> Result<bool, String> {
    let bounds = tile_bounds(tiles);
    for &[a, b] in pairs {
        validate_pair(&bounds, a, b)?;
    }
    for &[a, b] in pairs {
        let start = [
            bounds[a].0[0].max(bounds[b].0[0]),
            bounds[a].0[1].max(bounds[b].0[1]),
        ];
        let end = [
            bounds[a].1[0].min(bounds[b].1[0]),
            bounds[a].1[1].min(bounds[b].1[1]),
        ];
        let height = |tile: &Tile<'_>, x: i64, z: i64| {
            let width = tile.field.dimensions().0;
            tile.field.heights()[(z - tile.grid[1]) as usize * width + (x - tile.grid[0]) as usize]
        };
        for z in start[1]..=end[1] {
            for x in start[0]..=end[0] {
                if height(&tiles[a], x, z) != height(&tiles[b], x, z) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

impl crate::Scene {
    /// Find tiles connected to a seed on the same aligned sample grid.
    /// Overlapping tiles in the connected region are rejected as ambiguous.
    pub fn connected_terrain_tiles(&self, seed: u64) -> Result<Vec<u64>, String> {
        let fields: HashMap<_, _> = self.terrains.iter().map(|t| (t.mesh, t)).collect();
        let object = self
            .objects
            .iter()
            .find(|o| o.id == seed)
            .ok_or("Unknown terrain object")?;
        let field = object
            .mesh
            .and_then(|m| fields.get(&m).copied())
            .ok_or("Object is not terrain")?;
        let step = field.field.dimensions().2;
        let origin = TilePlacement::new(object, field).origin(field.field.dimensions())?;
        let mut selected = Vec::new();
        for object in &self.objects {
            let Some(field) = object.mesh.and_then(|m| fields.get(&m).copied()) else {
                continue;
            };
            if field.field.dimensions().2 != step {
                continue;
            }
            let Ok(candidate) = TilePlacement::new(object, field).origin(field.field.dimensions())
            else {
                continue;
            };
            let aligned = (0..2).all(|axis| {
                let offset = (candidate[axis] - origin[axis]) / f64::from(step);
                offset.abs() <= 1_000_000_000. && (offset - offset.round()).abs() <= 0.001
            });
            if aligned {
                selected.push((object, field));
            }
        }
        let tiles = aligned_tiles_from_assets(&selected)?;
        let bounds = tile_bounds(&tiles);
        let pairs = touching_pairs(&bounds);
        let mut neighbors = vec![Vec::new(); tiles.len()];
        for [a, b] in pairs {
            neighbors[a].push(b);
            neighbors[b].push(a);
        }
        let start = tiles
            .iter()
            .position(|t| t.id == seed)
            .ok_or("Invalid terrain seed")?;
        let mut visited = vec![false; tiles.len()];
        visited[start] = true;
        let mut pending = vec![start];
        while let Some(a) = pending.pop() {
            for &b in &neighbors[a] {
                validate_pair(&bounds, a, b)?;
                if !visited[b] {
                    visited[b] = true;
                    pending.push(b);
                }
            }
        }
        Ok(tiles
            .iter()
            .zip(visited)
            .filter_map(|(tile, found)| found.then_some(tile.id))
            .collect())
    }
    /// Find connected groups of aligned terrain objects sharing an edge or corner.
    /// Isolated objects are omitted. Heights may differ and can be repaired separately.
    pub fn terrain_seam_groups(&self, objects: &[u64]) -> Result<Vec<Vec<u64>>, String> {
        let (tiles, pairs) = layout_with_pairs(self, objects)?;
        let mut neighbors = vec![Vec::new(); tiles.len()];
        for [a, b] in pairs {
            neighbors[a].push(b);
            neighbors[b].push(a);
        }
        let mut visited = vec![false; tiles.len()];
        let mut groups = Vec::new();
        for start in 0..tiles.len() {
            if visited[start] {
                continue;
            }
            visited[start] = true;
            let mut pending = vec![start];
            let mut group = Vec::new();
            while let Some(index) = pending.pop() {
                let tile = &tiles[index];
                group.push(tile.id);
                for &other_index in &neighbors[index] {
                    if visited[other_index] {
                        continue;
                    }
                    visited[other_index] = true;
                    pending.push(other_index);
                }
            }
            if group.len() > 1 {
                group.sort_unstable();
                groups.push(group);
            }
        }
        Ok(groups)
    }

    /// Inspect shared border heights without changing the scene.
    pub fn inspect_terrain_seams(&self, objects: &[u64]) -> Result<TerrainSeamReport, String> {
        let tiles = layout(self, objects)?;
        Ok(report(&tiles, &boundaries(&tiles)))
    }

    /// Repair shared samples atomically. Other instances of the same mesh keep
    /// their original fields. Old assets remain available for external references.
    pub fn stitch_terrain_seams(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
    ) -> Result<TerrainStitchResult, String> {
        self.stitch_terrain_seams_inner(objects, policy, None)
    }

    /// Repair seams and remove replaced terrain assets that have no remaining
    /// scene references. Include mesh IDs used by external documents in
    /// `protected_meshes`. Source registrations and LODs are always retained.
    pub fn stitch_terrain_seams_with_cleanup(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
        protected_meshes: &[u64],
    ) -> Result<TerrainStitchResult, String> {
        self.stitch_terrain_seams_inner(objects, policy, Some(protected_meshes))
    }

    fn stitch_terrain_seams_inner(
        &mut self,
        objects: &[u64],
        policy: TerrainSeamPolicy,
        cleanup: Option<&[u64]>,
    ) -> Result<TerrainStitchResult, String> {
        let tiles = layout(self, objects)?;
        let points = boundaries(&tiles);
        let before = report(&tiles, &points);
        if before.mismatched_samples == 0 {
            return Ok(TerrainStitchResult {
                before,
                ..Default::default()
            });
        }
        let mut fields: Vec<_> = tiles.iter().map(|tile| tile.field.clone()).collect();
        let mut changed = BTreeSet::new();
        for members in points.values() {
            let height = match policy {
                TerrainSeamPolicy::LowestObjectId => {
                    tiles[members[0].0].field.heights()[members[0].1]
                }
                TerrainSeamPolicy::Average => {
                    (members
                        .iter()
                        .map(|&(i, s)| f64::from(tiles[i].field.heights()[s]))
                        .sum::<f64>()
                        / members.len() as f64) as f32
                }
            };
            for &(tile, sample) in members {
                if fields[tile].heights()[sample] != height {
                    std::sync::Arc::make_mut(&mut fields[tile].heights)[sample] = height;
                    changed.insert(tile);
                }
            }
        }
        let (next, update) = install_fields(self, &tiles, &fields, changed, cleanup)?;
        *self = next;
        Ok(TerrainStitchResult {
            before,
            changed_objects: update.changed_objects,
            previous_meshes: update.previous_meshes,
            removed_meshes: update.removed_meshes,
        })
    }
}

#[derive(Default)]
struct TileUpdate {
    changed_objects: Vec<u64>,
    previous_meshes: Vec<u64>,
    removed_meshes: Vec<u64>,
}

fn install_fields(
    scene: &crate::Scene,
    tiles: &[Tile<'_>],
    fields: &[HeightField],
    changed: BTreeSet<usize>,
    cleanup: Option<&[u64]>,
) -> Result<(crate::Scene, TileUpdate), String> {
    if changed.is_empty() {
        return Ok((scene.clone(), TileUpdate::default()));
    }
    let mut next = scene.clone();
    let mut changed_objects = Vec::new();
    let mut previous_meshes = BTreeSet::new();
    for index in changed {
        let id = tiles[index].id;
        let object = next
            .objects
            .iter()
            .position(|o| o.id == id)
            .ok_or("Missing terrain object")?;
        let old = next.objects[object].mesh.ok_or("Missing terrain mesh")?;
        let field = fields[index].clone();
        let geometry = match scene.asset(old) {
            Some(asset) => field.refresh_surface_mesh(tiles[index].field, &asset.mesh)?,
            None => field.to_mesh()?,
        };
        let asset = crate::MeshAsset::new("Edited terrain".into(), geometry)?;
        let mesh = asset.id;
        if next
            .terrains
            .iter()
            .any(|t| t.mesh == mesh && t.field != field)
        {
            return Err("Stitched terrain conflicts with an existing asset".into());
        }
        if next.terrain(mesh).is_none() {
            next.terrains.push(crate::TerrainAsset { mesh, field });
        }
        next.add_asset(asset)?;
        next.objects[object].mesh = Some(mesh);
        changed_objects.push(id);
        previous_meshes.insert(old);
    }
    let mut removed_meshes = Vec::new();
    if let Some(protected) = cleanup {
        for &mesh in &previous_meshes {
            let used = protected.contains(&mesh)
                || next.objects.iter().any(|o| o.mesh == Some(mesh))
                || next.asset_sources.iter().any(|s| s.mesh == mesh)
                || next.vegetation_mesh_bindings.iter().any(|b| b.mesh == mesh)
                || next
                    .lod_chains
                    .iter()
                    .any(|c| c.base == mesh || c.levels.iter().any(|l| l.mesh == mesh));
            if !used {
                next.terrains.retain(|t| t.mesh != mesh);
                next.assets.retain(|a| a.id != mesh);
                removed_meshes.push(mesh);
            }
        }
    }

    Ok((
        next,
        TileUpdate {
            changed_objects,
            previous_meshes: previous_meshes.into_iter().collect(),
            removed_meshes,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_touching_pairs(bounds: &[([i64; 2], [i64; 2])]) -> Vec<[usize; 2]> {
        let mut pairs = Vec::new();
        for i in 0..bounds.len() {
            for j in i + 1..bounds.len() {
                if (0..2).all(|axis| {
                    bounds[i].0[axis] <= bounds[j].1[axis] && bounds[j].0[axis] <= bounds[i].1[axis]
                }) {
                    pairs.push([i, j]);
                }
            }
        }
        pairs
    }

    #[test]
    fn shared_pair_search_matches_reference_for_touching_and_overlapping_tiles() {
        let mut seed = 42u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 32) % 100) as i64
        };
        for count in [0, 1, 8, 64, 256] {
            let bounds: Vec<_> = (0..count)
                .map(|_| {
                    let start = [next() - 50, next() - 50];
                    (start, [start[0] + next() % 12, start[1] + next() % 12])
                })
                .collect();
            assert_eq!(touching_pairs(&bounds), reference_touching_pairs(&bounds));
        }
        let edges = [([0, 0], [2, 2]), ([2, 0], [4, 2]), ([2, 2], [4, 4])];
        assert_eq!(touching_pairs(&edges), reference_touching_pairs(&edges));
    }

    #[test]
    fn budgeted_pair_search_preserves_order_and_respects_tile_budget() {
        let bounds: Vec<_> = (0..17)
            .map(|i| {
                let x = (i * 7) % 11;
                let z = (i * 3) % 7;
                ([x, z], [x + 3, z + 3])
            })
            .collect();
        for budget in [1, 4, usize::MAX] {
            let mut search = TouchingPairsWork::new(&bounds);
            let mut pairs = Vec::new();
            assert!(!search.step(&bounds, 0, &mut pairs));
            loop {
                let before = search.remaining(&bounds);
                let done = search.step(&bounds, budget, &mut pairs);
                assert!(before - search.remaining(&bounds) <= budget);
                if done {
                    break;
                }
            }
            assert_eq!(pairs, reference_touching_pairs(&bounds));
        }
    }

    #[test]
    fn spatial_tree_handles_coincident_centers_and_extreme_coordinates() {
        let mut bounds: Vec<_> = (0..64).map(|i| ([-i, -i], [i, i])).collect();
        bounds.extend([
            ([i64::MIN, i64::MIN], [i64::MIN + 2, i64::MIN + 2]),
            ([i64::MAX - 2, i64::MAX - 2], [i64::MAX, i64::MAX]),
            ([i64::MIN, -1], [i64::MAX, 1]),
        ]);
        bounds.reverse();
        let mut search = TouchingPairsWork::new(&bounds);
        let mut pairs = Vec::new();
        while !search.step(&bounds, 3, &mut pairs) {}
        assert_eq!(pairs, reference_touching_pairs(&bounds));
    }

    #[test]
    fn dense_pair_queries_resume_within_a_tile() {
        let bounds = vec![([0, 0], [10, 10]); 128];
        let mut search = TouchingPairsWork::new(&bounds);
        let mut pairs = Vec::new();
        let mut partial_query = false;
        loop {
            let (done, used) = search.step_with_work(&bounds, 7, &mut pairs);
            assert!(used <= 7);
            partial_query |= search.query.is_some();
            if done {
                break;
            }
            assert!(used > 0);
        }
        assert!(partial_query);
        assert_eq!(pairs, reference_touching_pairs(&bounds));
    }

    #[test]
    #[ignore = "synthetic terrain pair scheduling benchmark"]
    fn benchmark_budgeted_pair_search() {
        use std::time::Instant;
        let bounds: Vec<_> = (0..64)
            .flat_map(|z| (0..64).map(move |x| ([x * 16, z * 16], [x * 16 + 16, z * 16 + 16])))
            .collect();
        let start = Instant::now();
        let mut search = TouchingPairsWork::new(&bounds);
        let mut pairs = Vec::new();
        let mut build_steps = Vec::new();
        while search.built != bounds.len() {
            let step = Instant::now();
            assert!(!search.step(&bounds, 64, &mut pairs));
            build_steps.push(step.elapsed());
        }
        let build = start.elapsed();
        let mut steps = Vec::new();
        loop {
            let start = Instant::now();
            let done = search.step(&bounds, 64, &mut pairs);
            steps.push(start.elapsed());
            if done {
                break;
            }
        }
        assert_eq!(pairs, touching_pairs(&bounds));
        steps.sort_unstable();
        build_steps.sort_unstable();
        eprintln!(
            "4096 tiles, 64 operations per step, build={build:?}, build p95={:?}, peak={:?}, query p95={:?}, peak={:?}",
            build_steps[build_steps.len() * 95 / 100],
            build_steps.last().unwrap(),
            steps[steps.len() * 95 / 100],
            steps.last().unwrap()
        );
    }

    #[test]
    #[ignore = "synthetic terrain tile pair benchmark"]
    fn benchmark_shared_terrain_pair_search() {
        use std::{hint::black_box, time::Instant};
        let bounds: Vec<_> = (0..16)
            .flat_map(|z| (0..16).map(move |x| ([x * 16, z * 16], [x * 16 + 16, z * 16 + 16])))
            .collect();
        for shared in [false, true] {
            let start = Instant::now();
            for _ in 0..100 {
                if shared {
                    let pairs = touching_pairs(black_box(&bounds));
                    black_box(pairs.iter().any(|&[a, b]| {
                        (0..2).all(|axis| {
                            bounds[a].0[axis] < bounds[b].1[axis]
                                && bounds[b].0[axis] < bounds[a].1[axis]
                        })
                    }));
                } else {
                    let mut overlaps = 0;
                    for i in 0..bounds.len() {
                        for j in i + 1..bounds.len() {
                            if (0..2).all(|axis| {
                                bounds[i].0[axis] < bounds[j].1[axis]
                                    && bounds[j].0[axis] < bounds[i].1[axis]
                            }) {
                                overlaps += 1;
                            }
                        }
                    }
                    black_box(overlaps);
                    black_box(reference_touching_pairs(black_box(&bounds)));
                }
            }
            eprintln!(
                "256 tiles, 100 setup searches, shared={shared}: {:?}",
                start.elapsed()
            );
        }
    }

    /// Synthetic CPU benchmark. Includes mesh regeneration for the stroke.
    #[test]
    #[ignore = "Run explicitly in release mode with --nocapture"]
    fn benchmark_terrain_seam_inspection_and_stroke() {
        use std::{hint::black_box, time::Instant};

        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        for z in 0..257 {
            for x in 0..257 {
                bytes.push(((x * 3 + z * 5) % 256) as u8);
            }
        }
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Benchmark", &map, 65).unwrap();
        let start = Instant::now();
        for _ in 0..100 {
            black_box(scene.inspect_terrain_seams(&ids).unwrap());
        }
        let inspect_time = start.elapsed();
        let start = Instant::now();
        let result = scene
            .sculpt_terrain_tiles(
                &ids,
                [0., 0.],
                crate::Brush {
                    mode: crate::BrushMode::Smooth,
                    radius: 8.,
                    strength: 0.5,
                },
            )
            .unwrap();
        let stroke_time = start.elapsed();
        assert!(!result.changed_objects.is_empty());
        assert_eq!(
            scene
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        eprintln!(
            "{} tiles, 100 inspections {:?}, one smooth stroke with mesh rebuild {:?}",
            ids.len(),
            inspect_time,
            stroke_time
        );
    }

    fn scene_with_changed_tile() -> (crate::Scene, Vec<u64>) {
        let mut bytes = b"P5\n5 5\n255\n".to_vec();
        bytes.extend([0; 25]);
        let map = crate::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let mut field = scene
            .terrain(scene.objects[0].mesh.unwrap())
            .unwrap()
            .clone();
        std::sync::Arc::make_mut(&mut field.heights).fill(4.0);
        let asset = crate::MeshAsset::new("Edited".into(), field.to_mesh().unwrap()).unwrap();
        let mesh = scene.add_asset(asset).unwrap();
        scene.terrains.push(crate::TerrainAsset { mesh, field });
        scene.objects[0].mesh = Some(mesh);
        (scene, ids)
    }

    #[test]
    fn stitches_shared_edges_and_corners_without_changing_other_instances() {
        let (mut scene, ids) = scene_with_changed_tile();
        let other = scene.objects[3].mesh;
        let before = scene.inspect_terrain_seams(&ids).unwrap();
        assert_eq!(before.mismatched_samples, 5);
        assert_eq!(before.max_height_difference, 4.0);
        let result = scene
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::Average)
            .unwrap();
        assert_eq!(result.changed_objects.len(), 4);
        assert_ne!(scene.objects[3].mesh, other);
        let first = scene.terrain(scene.objects[0].mesh.unwrap()).unwrap();
        assert_eq!(first.heights()[8], 1.0);
        let last = scene.terrain(scene.objects[3].mesh.unwrap()).unwrap();
        assert_eq!(last.heights()[0], 1.0);
        assert_eq!(
            scene
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        assert!(scene.terrain(other.unwrap()).is_some());
        assert!(scene
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::Average)
            .unwrap()
            .changed_objects
            .is_empty());
        let encoded = crate::scene_io::encode(&scene).unwrap();
        let restored = crate::scene_io::decode(&encoded).unwrap();
        assert_eq!(
            restored
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
    }

    #[test]
    fn seam_normals_require_matching_heights() {
        let (mut scene, ids) = scene_with_changed_tile();
        assert!(scene.terrain_seam_normals(&ids).is_err());
        scene
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::Average)
            .unwrap();
        assert!(scene.terrain_seam_normals(&ids).is_ok());
    }

    #[test]
    fn discovers_connected_tiles_including_corners_and_omits_isolated_tiles() {
        let (mut scene, ids) = scene_with_changed_tile();
        // Moving the last tile away leaves the other three connected.
        scene.objects[3].transform.position[0] += 20.;
        let mut reversed = ids.clone();
        reversed.reverse();
        assert_eq!(
            scene.terrain_seam_groups(&reversed).unwrap(),
            vec![ids[..3].to_vec()]
        );
        // Only diagonal contact remains between the first and last tiles.
        scene.objects[1].transform.position[0] += 40.;
        scene.objects[2].transform.position[0] += 60.;
        assert!(scene.terrain_seam_groups(&ids).unwrap().is_empty());
        scene.objects[3].transform.position[0] -= 20.;
        assert_eq!(
            scene.terrain_seam_groups(&ids).unwrap(),
            vec![vec![ids[0], ids[3]]]
        );
        assert!(scene.terrain_seam_groups(&[ids[0], ids[0]]).is_err());
        scene.objects[3].transform.position = scene.objects[0].transform.position;
        assert!(scene.terrain_seam_groups(&ids).is_err());
    }

    #[test]
    fn lowest_id_is_deterministic_and_invalid_layout_is_atomic() {
        let (mut scene, mut ids) = scene_with_changed_tile();
        let original = scene.clone();
        scene.objects[1].transform.position[0] += 0.5;
        let invalid = scene.clone();
        assert!(scene
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::Average)
            .is_err());
        assert_eq!(scene, invalid);
        scene = original;
        ids.reverse();
        let result = scene
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::LowestObjectId)
            .unwrap();
        assert!(!result.changed_objects.contains(&1));
        assert_eq!(
            scene
                .inspect_terrain_seams(&ids)
                .unwrap()
                .mismatched_samples,
            0
        );
        assert!(scene.inspect_terrain_seams(&[1, 1]).is_err());
        scene.objects[1].transform.position[0] = scene.objects[0].transform.position[0];
        scene.objects[1].transform.position[2] = scene.objects[0].transform.position[2];
        assert!(scene.inspect_terrain_seams(&ids).is_err());
    }

    #[test]
    fn cleanup_respects_external_and_source_references_above_the_legacy_asset_limit() {
        let (mut scene, ids) = scene_with_changed_tile();
        for height in 10..262 {
            let field = HeightField::flat(2, 2, 1.0, height as f32).unwrap();
            let asset = crate::MeshAsset::new("Other".into(), field.to_mesh().unwrap()).unwrap();
            let mesh = scene.add_asset(asset).unwrap();
            scene.terrains.push(crate::TerrainAsset { mesh, field });
        }
        assert_eq!(scene.terrains.len(), 254);
        let old = scene.objects[0].mesh.unwrap();
        let mut retained = scene.clone();
        retained
            .stitch_terrain_seams(&ids, TerrainSeamPolicy::Average)
            .unwrap();
        assert!(retained.asset(old).is_some());
        let mut protected = scene.clone();
        let protected_result = protected
            .stitch_terrain_seams_with_cleanup(&ids, TerrainSeamPolicy::Average, &[old])
            .unwrap();
        assert!(!protected_result.removed_meshes.contains(&old));
        assert!(protected.asset(old).is_some());
        let result = scene
            .stitch_terrain_seams_with_cleanup(&ids, TerrainSeamPolicy::Average, &[])
            .unwrap();
        assert!(result.removed_meshes.contains(&old));
        assert!(scene.terrains.len() >= 254);
        assert!(scene.asset(old).is_none());

        let (mut scene, ids) = scene_with_changed_tile();
        let old = scene.objects[0].mesh.unwrap();
        scene.register_source(old, "ground.pgm".into()).unwrap();
        let result = scene
            .stitch_terrain_seams_with_cleanup(&ids, TerrainSeamPolicy::Average, &[])
            .unwrap();
        assert!(!result.removed_meshes.contains(&old));
        assert!(scene.asset(old).is_some());
    }
}
