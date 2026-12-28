use crate::Scene;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::io::{BufRead, Cursor, Write};
use std::sync::OnceLock;

/// Maximum cell references stored for one item before using the sparse path.
pub const MAX_CELLS_PER_ITEM: u64 = 4096;
/// Historical format guard retained for API compatibility. Index IO has no fixed byte ceiling.
pub const MAX_WORLD_INDEX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct CellSpan {
    next: Option<CellCoord>,
    min: CellCoord,
    max: CellCoord,
}

impl CellSpan {
    fn new(min: CellCoord, max: CellCoord) -> Self {
        Self {
            next: Some(min),
            min,
            max,
        }
    }
}

impl Iterator for CellSpan {
    type Item = CellCoord;

    fn next(&mut self) -> Option<Self::Item> {
        let cell = self.next?;
        self.next = if cell.z < self.max.z {
            Some(CellCoord {
                x: cell.x,
                z: cell.z + 1,
            })
        } else if cell.x < self.max.x {
            Some(CellCoord {
                x: cell.x + 1,
                z: self.min.z,
            })
        } else {
            None
        };
        Some(cell)
    }
}

/// Horizontal world coordinates. Cells include their lower edge and exclude their upper edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellCoord {
    pub x: i32,
    pub z: i32,
}

/// A closed horizontal bounding box in world units, using doubles for large worlds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartitionBounds {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

impl PartitionBounds {
    pub fn new(min: [f64; 2], max: [f64; 2]) -> Result<Self, String> {
        if !min.iter().chain(&max).all(|v| v.is_finite()) || (0..2).any(|i| min[i] > max[i]) {
            return Err("Invalid world bounds".into());
        }
        Ok(Self { min, max })
    }

    pub fn intersects(self, other: Self) -> bool {
        (0..2).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }
}

#[derive(Debug)]
struct WideNode {
    bounds: PartitionBounds,
    children: Option<(usize, usize)>,
    parent: Option<usize>,
    range: std::ops::Range<usize>,
}

#[derive(Debug)]
struct WideBoundsTree {
    entries: Vec<(u64, PartitionBounds)>,
    nodes: Vec<WideNode>,
    locations: HashMap<u64, (usize, usize)>,
    cost: f64,
    build_quality: f64,
}

impl WideBoundsTree {
    fn build(items: &BTreeMap<u64, PartitionBounds>, wide: &BTreeSet<u64>) -> Self {
        let mut tree = Self {
            entries: wide.iter().map(|id| (*id, items[id])).collect(),
            nodes: Vec::new(),
            locations: HashMap::with_capacity(wide.len()),
            cost: 0.,
            build_quality: 0.,
        };
        if !tree.entries.is_empty() {
            tree.split(0, tree.entries.len());
            for (node, leaf) in tree
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.children.is_none())
            {
                for position in leaf.range.clone() {
                    tree.locations
                        .insert(tree.entries[position].0, (position, node));
                }
            }
            tree.cost = tree.nodes.iter().map(Self::node_cost).sum();
            tree.build_quality = tree.quality();
        }
        tree
    }

    fn split(&mut self, start: usize, end: usize) -> usize {
        let mut bounds = self.entries[start].1;
        for &(_, other) in &self.entries[start + 1..end] {
            for axis in 0..2 {
                bounds.min[axis] = bounds.min[axis].min(other.min[axis]);
                bounds.max[axis] = bounds.max[axis].max(other.max[axis]);
            }
        }
        let index = self.nodes.len();
        self.nodes.push(WideNode {
            bounds,
            children: None,
            parent: None,
            range: start..end,
        });
        if end - start > 8 {
            let axis = usize::from(bounds.max[1] - bounds.min[1] > bounds.max[0] - bounds.min[0]);
            let center = |b: PartitionBounds| b.min[axis] * 0.5 + b.max[axis] * 0.5;
            let middle = start + (end - start) / 2;
            self.entries[start..end].select_nth_unstable_by(middle - start, |a, b| {
                center(a.1).total_cmp(&center(b.1)).then(a.0.cmp(&b.0))
            });
            let left = self.split(start, middle);
            let right = self.split(middle, end);
            self.nodes[index].children = Some((left, right));
            self.nodes[left].parent = Some(index);
            self.nodes[right].parent = Some(index);
        }
        index
    }

    fn union(a: PartitionBounds, b: PartitionBounds) -> PartitionBounds {
        PartitionBounds {
            min: std::array::from_fn(|i| a.min[i].min(b.min[i])),
            max: std::array::from_fn(|i| a.max[i].max(b.max[i])),
        }
    }

    fn perimeter(bounds: PartitionBounds) -> f64 {
        (bounds.max[0] - bounds.min[0]) + (bounds.max[1] - bounds.min[1])
    }

    fn node_cost(node: &WideNode) -> f64 {
        let weight = if node.children.is_some() {
            1
        } else {
            node.range.len()
        };
        Self::perimeter(node.bounds) * weight as f64
    }

    fn quality(&self) -> f64 {
        self.nodes.first().map_or(0., |root| {
            self.cost / Self::perimeter(root.bounds).max(f64::MIN_POSITIVE)
        })
    }

    /// Refit one changed item. Return false when a fresh spatial layout is needed.
    fn refit(&mut self, id: u64, bounds: PartitionBounds) -> bool {
        let Some(&(position, leaf)) = self.locations.get(&id) else {
            return false;
        };
        self.entries[position].1 = bounds;
        let mut current = Some(leaf);
        while let Some(index) = current {
            let old_cost = Self::node_cost(&self.nodes[index]);
            let new_bounds = if let Some((left, right)) = self.nodes[index].children {
                Self::union(self.nodes[left].bounds, self.nodes[right].bounds)
            } else {
                let mut entries = self.entries[self.nodes[index].range.clone()].iter();
                let mut bounds = entries.next().unwrap().1;
                for &(_, other) in entries {
                    bounds = Self::union(bounds, other);
                }
                bounds
            };
            self.nodes[index].bounds = new_bounds;
            self.cost += Self::node_cost(&self.nodes[index]) - old_cost;
            current = self.nodes[index].parent;
        }
        self.cost.is_finite() && self.quality() <= self.build_quality * 1.5
    }

    fn query(&self, bounds: PartitionBounds, result: &mut BTreeSet<u64>) {
        let mut stack = Vec::new();
        if !self.nodes.is_empty() {
            stack.push(0);
        }
        while let Some(index) = stack.pop() {
            let node = &self.nodes[index];
            if !node.bounds.intersects(bounds) {
                continue;
            }
            if let Some((left, right)) = node.children {
                stack.push(right);
                stack.push(left);
            } else {
                result.extend(
                    self.entries[node.range.clone()]
                        .iter()
                        .filter_map(|&(id, item)| item.intersects(bounds).then_some(id)),
                );
            }
        }
    }
}

/// Deterministic spatial index with a bounding hierarchy for large items.
#[derive(Debug)]
pub struct WorldPartition {
    cell_size: f64,
    cells: BTreeMap<CellCoord, BTreeSet<u64>>,
    items: BTreeMap<u64, PartitionBounds>,
    wide_items: BTreeSet<u64>,
    wide_index: OnceLock<WideBoundsTree>,
    scene_transforms: Option<Box<crate::WorldTransformCache>>,
    scene_bounds_cache: HashMap<u64, SceneBoundsEntry>,
}

#[derive(Clone, Copy, Debug)]
struct SceneBoundsEntry {
    world: crate::Affine,
    local: [[f32; 3]; 2],
    bounds: PartitionBounds,
}

struct SceneBoundsChanges {
    entries: Vec<(u64, SceneBoundsEntry)>,
    reused: usize,
}

/// Changes applied when refreshing an index from an authored scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldPartitionUpdate {
    pub added: usize,
    pub moved: usize,
    pub removed: usize,
    pub unchanged: usize,
    /// Objects whose cached world bounds were reused.
    pub bounds_reused: usize,
    /// Objects whose world bounds were calculated during this refresh.
    pub bounds_computed: usize,
}

impl Clone for WorldPartition {
    fn clone(&self) -> Self {
        Self {
            cell_size: self.cell_size,
            cells: self.cells.clone(),
            items: self.items.clone(),
            wide_items: self.wide_items.clone(),
            wide_index: OnceLock::new(),
            scene_transforms: None,
            scene_bounds_cache: HashMap::new(),
        }
    }
}

impl PartialEq for WorldPartition {
    fn eq(&self, other: &Self) -> bool {
        self.cell_size == other.cell_size
            && self.cells == other.cells
            && self.items == other.items
            && self.wide_items == other.wide_items
    }
}

impl WorldPartition {
    pub fn new(cell_size: f64) -> Result<Self, String> {
        if !cell_size.is_finite() || cell_size <= 0. || cell_size > f64::MAX / 4_294_967_296. {
            return Err("Cell size must be finite and positive".into());
        }
        Ok(Self {
            cell_size,
            cells: BTreeMap::new(),
            items: BTreeMap::new(),
            wide_items: BTreeSet::new(),
            wide_index: OnceLock::new(),
            scene_transforms: None,
            scene_bounds_cache: HashMap::new(),
        })
    }

    pub fn cell_size(&self) -> f64 {
        self.cell_size
    }

    /// Index scene objects using their composed transforms and all referenced LOD bounds.
    pub fn from_scene(scene: &Scene, cell_size: f64) -> Result<Self, String> {
        let transforms = scene.world_transforms()?;
        Self::from_scene_transforms(scene, cell_size, &transforms)
    }

    /// Build an index with bounds and transform snapshots for subsequent scene edits.
    pub fn from_scene_cached(scene: &Scene, cell_size: f64) -> Result<Self, String> {
        let mut cache = crate::WorldTransformCache::default();
        let transforms = cache.resolve(scene)?;
        let mut index = Self::from_scene_transforms_cached(scene, cell_size, &transforms, true)?;
        index.scene_transforms = Some(Box::new(cache));
        Ok(index)
    }

    pub(crate) fn from_scene_transforms(
        scene: &Scene,
        cell_size: f64,
        transforms: &[crate::Affine],
    ) -> Result<Self, String> {
        Self::from_scene_transforms_cached(scene, cell_size, transforms, false)
    }

    fn from_scene_transforms_cached(
        scene: &Scene,
        cell_size: f64,
        transforms: &[crate::Affine],
        cache_bounds: bool,
    ) -> Result<Self, String> {
        let mut index = Self::new(cell_size)?;
        let empty = HashMap::new();
        let bounds = Self::scene_bounds(scene, transforms, cache_bounds.then_some(&empty))?;
        for &(id, entry) in &bounds.entries {
            index.insert(id, entry.bounds)?;
        }
        if cache_bounds {
            index.scene_bounds_cache.extend(bounds.entries);
        }
        Ok(index)
    }

    /// Refresh bounds from the current scene, preserving the index for unchanged
    /// objects and refitting large moved objects. Invalid scenes leave it intact.
    pub fn refresh_from_scene(&mut self, scene: &Scene) -> Result<WorldPartitionUpdate, String> {
        let transforms = self
            .scene_transforms
            .get_or_insert_with(Default::default)
            .resolve(scene)?;
        let bounds = Self::scene_bounds(scene, &transforms, Some(&self.scene_bounds_cache))?;
        for &(id, entry) in &bounds.entries {
            if id == 0 {
                return Err("World item ID must be nonzero".into());
            }
            self.item_span(entry.bounds)?;
        }
        let ids: HashSet<_> = scene.objects.iter().map(|object| object.id).collect();
        let removed: Vec<_> = self
            .items
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        let mut update = WorldPartitionUpdate {
            removed: removed.len(),
            unchanged: bounds.reused,
            bounds_reused: bounds.reused,
            bounds_computed: bounds.entries.len(),
            ..Default::default()
        };
        for id in removed {
            self.remove(id);
        }
        for &(id, entry) in &bounds.entries {
            let bound = entry.bounds;
            match self.items.get(&id) {
                Some(previous) if *previous == bound => update.unchanged += 1,
                Some(_) => {
                    self.insert(id, bound)?;
                    update.moved += 1;
                }
                None => {
                    self.insert(id, bound)?;
                    update.added += 1;
                }
            }
        }
        self.scene_bounds_cache.retain(|id, _| ids.contains(id));
        self.scene_bounds_cache.extend(bounds.entries);
        Ok(update)
    }

    fn scene_bounds(
        scene: &Scene,
        transforms: &[crate::Affine],
        previous: Option<&HashMap<u64, SceneBoundsEntry>>,
    ) -> Result<SceneBoundsChanges, String> {
        if transforms.len() != scene.objects.len() {
            return Err("World transform count does not match scene".into());
        }
        let mut entries = Vec::new();
        let mut reused = 0;
        let mut meshes: BTreeMap<_, _> = scene
            .assets
            .iter()
            .map(|a| (a.id, a.mesh.bounds()))
            .collect();
        if meshes.len() != scene.assets.len() {
            return Err("Duplicate world mesh ID".into());
        }
        for chain in &scene.lod_chains {
            let mut bounds = *meshes.get(&chain.base).ok_or("Missing base world mesh")?;
            for level in &chain.levels {
                let other = meshes.get(&level.mesh).ok_or("Missing world LOD mesh")?;
                for axis in 0..3 {
                    bounds[0][axis] = bounds[0][axis].min(other[0][axis]);
                    bounds[1][axis] = bounds[1][axis].max(other[1][axis]);
                }
            }
            meshes.insert(chain.base, bounds);
        }
        let mut colliders = std::collections::HashMap::new();
        for collider in &scene.box_colliders {
            collider.validate()?;
            if colliders
                .insert(collider.object, collider.half_extents)
                .is_some()
            {
                return Err("Duplicate world box collider".into());
            }
        }
        for (object, &world) in scene.objects.iter().zip(transforms) {
            let mut local = match object.mesh {
                Some(id) => *meshes.get(&id).ok_or("Missing world mesh")?,
                None => [[-0.5; 3], [0.5; 3]],
            };
            if let Some(extents) = colliders.remove(&object.id) {
                for (axis, extent) in extents.into_iter().enumerate() {
                    local[0][axis] = local[0][axis].min(-extent);
                    local[1][axis] = local[1][axis].max(extent);
                }
            }
            let cached = previous
                .and_then(|entries| entries.get(&object.id))
                .filter(|entry| entry.world == world && entry.local == local);
            if cached.is_some() {
                reused += 1;
                continue;
            }
            let result = {
                let mut min = [f64::INFINITY; 2];
                let mut max = [f64::NEG_INFINITY; 2];
                for corner in 0..8 {
                    let p = world.point(std::array::from_fn(|i| local[(corner >> i) & 1][i]));
                    if !p.iter().all(|v| v.is_finite()) {
                        return Err("World bounds overflow".into());
                    }
                    for (axis, value) in [p[0] as f64, p[2] as f64].into_iter().enumerate() {
                        min[axis] = min[axis].min(value);
                        max[axis] = max[axis].max(value);
                    }
                }
                SceneBoundsEntry {
                    world,
                    local,
                    bounds: PartitionBounds::new(min, max)?,
                }
            };
            entries.push((object.id, result));
        }
        if !colliders.is_empty() {
            return Err("Missing world box collider object".into());
        }
        Ok(SceneBoundsChanges { entries, reused })
    }

    /// Serialize the source bounds. Cell membership is rebuilt on load.
    pub fn encode(&self) -> Result<String, String> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes).map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// Write records incrementally to a buffered writer.
    pub fn write_to(&self, mut writer: impl Write) -> std::io::Result<()> {
        writeln!(writer, "gana-world-index 1\ncell-size {}", self.cell_size)?;
        for (&id, bounds) in &self.items {
            writeln!(
                writer,
                "item {id} {} {} {} {}",
                bounds.min[0], bounds.min[1], bounds.max[0], bounds.max[1]
            )?;
        }
        Ok(())
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        Self::read_from(Cursor::new(text))
    }

    /// Read records incrementally without retaining the serialized document.
    pub fn read_from(reader: impl BufRead) -> Result<Self, String> {
        let mut lines = reader.lines();
        let header = lines.next().transpose().map_err(|e| e.to_string())?;
        if header.as_deref() != Some("gana-world-index 1") {
            return Err("Unsupported world index format".into());
        }
        let size = lines
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .as_deref()
            .and_then(|s| s.strip_prefix("cell-size "))
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or("Invalid world cell size")?;
        let mut partition = Self::new(size)?;
        for line in lines {
            let line = line.map_err(|e| e.to_string())?;
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["item", id, x0, z0, x1, z1] = fields.as_slice() else {
                return Err("Invalid world index record".into());
            };
            let id = id.parse::<u64>().map_err(|_| "Invalid world item ID")?;
            if partition.items.contains_key(&id) {
                return Err("Duplicate world item".into());
            }
            let number = |v: &str| v.parse::<f64>().map_err(|_| "Invalid world bound");
            let bounds =
                PartitionBounds::new([number(x0)?, number(z0)?], [number(x1)?, number(z1)?])?;
            partition.insert(id, bounds)?;
        }
        Ok(partition)
    }

    pub fn cell_at(&self, point: [f64; 2]) -> Result<CellCoord, String> {
        let mut coord = [0; 2];
        for i in 0..2 {
            let value = (point[i] / self.cell_size).floor();
            if !value.is_finite() || value < i32::MIN as f64 || value > i32::MAX as f64 {
                return Err("World coordinate is outside the partition range".into());
            }
            coord[i] = value as i32;
        }
        Ok(CellCoord {
            x: coord[0],
            z: coord[1],
        })
    }

    pub fn cell_bounds(&self, cell: CellCoord) -> PartitionBounds {
        let min = [
            cell.x as f64 * self.cell_size,
            cell.z as f64 * self.cell_size,
        ];
        PartitionBounds {
            min,
            max: [min[0] + self.cell_size, min[1] + self.cell_size],
        }
    }

    fn span(&self, bounds: PartitionBounds) -> Result<(CellCoord, CellCoord), String> {
        PartitionBounds::new(bounds.min, bounds.max)?;
        Ok((self.cell_at(bounds.min)?, self.cell_at(bounds.max)?))
    }

    fn item_span(&self, bounds: PartitionBounds) -> Result<(CellCoord, CellCoord, bool), String> {
        let (min, max) = self.span(bounds)?;
        let width = (i64::from(max.x) - i64::from(min.x) + 1) as u64;
        let depth = (i64::from(max.z) - i64::from(min.z) + 1) as u64;
        let wide = width
            .checked_mul(depth)
            .is_none_or(|n| n > MAX_CELLS_PER_ITEM);
        Ok((min, max, wide))
    }

    /// Insert or move an item. Invalid updates leave the previous index intact.
    pub fn insert(&mut self, id: u64, bounds: PartitionBounds) -> Result<(), String> {
        if id == 0 {
            return Err("World item ID must be nonzero".into());
        }
        let (min, max, wide) = self.item_span(bounds)?;
        if self.items.get(&id) == Some(&bounds) {
            return Ok(());
        }
        self.scene_bounds_cache.remove(&id);
        if wide && self.wide_items.contains(&id) {
            self.items.insert(id, bounds);
            let keep = self
                .wide_index
                .get_mut()
                .is_none_or(|tree| tree.refit(id, bounds));
            if !keep {
                self.wide_index.take();
            }
            return Ok(());
        }
        self.remove(id);
        if wide {
            self.wide_items.insert(id);
            self.wide_index.take();
        } else {
            for cell in CellSpan::new(min, max) {
                self.cells.entry(cell).or_default().insert(id);
            }
        }
        self.items.insert(id, bounds);
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let Some(bounds) = self.items.remove(&id) else {
            return false;
        };
        self.scene_bounds_cache.remove(&id);
        if self.wide_items.remove(&id) {
            self.wide_index.take();
            return true;
        }
        let (min, max) = self.span(bounds).expect("indexed bounds are valid");
        for cell in CellSpan::new(min, max) {
            if let Some(items) = self.cells.get_mut(&cell) {
                items.remove(&id);
                if items.is_empty() {
                    self.cells.remove(&cell);
                }
            }
        }
        true
    }

    pub fn bounds(&self, id: u64) -> Option<PartitionBounds> {
        self.items.get(&id).copied()
    }

    pub fn occupied_cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        let mut regular = self.cells.keys().copied().peekable();
        let mut spans: Vec<_> = self
            .wide_items
            .iter()
            .map(|id| {
                let (min, max) = self.span(self.items[id]).expect("indexed bounds are valid");
                CellSpan::new(min, max)
            })
            .collect();
        let mut heap = BinaryHeap::new();
        for (index, span) in spans.iter_mut().enumerate() {
            if let Some(cell) = span.next() {
                heap.push(Reverse((cell, index)));
            }
        }
        std::iter::from_fn(move || {
            let cell = match (regular.peek().copied(), heap.peek().map(|v| v.0 .0)) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => return None,
            };
            if regular.peek() == Some(&cell) {
                regular.next();
            }
            while heap.peek().is_some_and(|v| v.0 .0 == cell) {
                let Reverse((_, index)) = heap.pop().unwrap();
                if let Some(next) = spans[index].next() {
                    heap.push(Reverse((next, index)));
                }
            }
            Some(cell)
        })
    }

    /// Return occupied cells in a horizontal search square without scanning the whole world.
    pub fn cells_near(&self, point: [f64; 2], distance: f64) -> Result<Vec<CellCoord>, String> {
        if !point.iter().all(|v| v.is_finite()) || !distance.is_finite() || distance < 0. {
            return Err("Invalid world cell search".into());
        }
        let low = point.map(|v| ((v - distance) / self.cell_size).floor() as i32);
        let high = point.map(|v| ((v + distance) / self.cell_size).floor() as i32);
        let mut cells: BTreeSet<_> = self
            .cells
            .range(
                CellCoord {
                    x: low[0],
                    z: i32::MIN,
                }..=CellCoord {
                    x: high[0],
                    z: i32::MAX,
                },
            )
            .map(|(cell, _)| *cell)
            .filter(|cell| cell.z >= low[1] && cell.z <= high[1])
            .collect();
        let mut wide = BTreeSet::new();
        if !self.wide_items.is_empty() {
            let mut search = PartitionBounds {
                min: self
                    .cell_bounds(CellCoord {
                        x: low[0],
                        z: low[1],
                    })
                    .min,
                max: self
                    .cell_bounds(CellCoord {
                        x: high[0],
                        z: high[1],
                    })
                    .max,
            };
            // Cell multiplication and division can round differently at edges.
            for axis in 0..2 {
                let pad = (search.min[axis].abs().max(search.max[axis].abs()) + self.cell_size)
                    * f64::EPSILON
                    * 4.;
                search.min[axis] -= pad;
                search.max[axis] += pad;
            }
            self.wide_index
                .get_or_init(|| WideBoundsTree::build(&self.items, &self.wide_items))
                .query(search, &mut wide);
        }
        for id in wide {
            let (min, max) = self.span(self.items[&id])?;
            let min = CellCoord {
                x: min.x.max(low[0]),
                z: min.z.max(low[1]),
            };
            let max = CellCoord {
                x: max.x.min(high[0]),
                z: max.z.min(high[1]),
            };
            if min.x <= max.x && min.z <= max.z {
                cells.extend(CellSpan::new(min, max));
            }
        }
        Ok(cells.into_iter().collect())
    }

    /// Return intersecting IDs once each, in ascending order.
    pub fn query(&self, bounds: PartitionBounds) -> Result<Vec<u64>, String> {
        PartitionBounds::new(bounds.min, bounds.max)?;
        // Queries may extend beyond the indexed coordinate range. Saturation
        // keeps the search valid and the final bounds test removes false hits.
        let cell = |point: [f64; 2]| CellCoord {
            x: (point[0] / self.cell_size).floor() as i32,
            z: (point[1] / self.cell_size).floor() as i32,
        };
        let (min, max) = (cell(bounds.min), cell(bounds.max));
        let mut candidates = BTreeSet::new();
        for (cell, ids) in self.cells.range(
            CellCoord {
                x: min.x,
                z: i32::MIN,
            }..=CellCoord {
                x: max.x,
                z: i32::MAX,
            },
        ) {
            if cell.z >= min.z && cell.z <= max.z {
                candidates.extend(ids);
            }
        }
        if !self.wide_items.is_empty() {
            self.wide_index
                .get_or_init(|| WideBoundsTree::build(&self.items, &self.wide_items))
                .query(bounds, &mut candidates);
        }
        Ok(candidates
            .into_iter()
            .filter(|id| self.items[id].intersects(bounds))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SceneObject, Transform};

    fn bounds(min: [f64; 2], max: [f64; 2]) -> PartitionBounds {
        PartitionBounds::new(min, max).unwrap()
    }

    #[test]
    fn scene_bounds_include_scaled_box_colliders() {
        use crate::{BoxCollider, Scene};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Collider".into(),
            transform: Transform {
                position: [10., 0., 20.],
                scale: [2., 1., 3.],
                ..Default::default()
            },
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [4., 1., 2.],
            trigger: false,
            body: None,
        });
        let partition = WorldPartition::from_scene(&scene, 10.).unwrap();
        assert_eq!(partition.bounds(1).unwrap(), bounds([2., 14.], [18., 26.]));
    }

    #[test]
    fn negative_coordinates_and_boundaries_use_floor() {
        let p = WorldPartition::new(10.).unwrap();
        assert_eq!(p.cell_at([-0.1, -10.]).unwrap(), CellCoord { x: -1, z: -1 });
        assert_eq!(p.cell_at([10., 0.]).unwrap(), CellCoord { x: 1, z: 0 });
        assert_eq!(
            p.cell_bounds(CellCoord { x: -1, z: 1 }),
            bounds([-10., 10.], [0., 20.])
        );
        assert!(p.cell_at([f64::NAN, 0.]).is_err());
        assert!(WorldPartition::new(0.).is_err());
    }

    #[test]
    fn nearby_cells_exclude_distant_cells_and_validate_radius() {
        let mut p = WorldPartition::new(10.).unwrap();
        p.insert(1, bounds([-9., -9.], [-8., -8.])).unwrap();
        p.insert(2, bounds([1000., 1000.], [1001., 1001.])).unwrap();
        assert_eq!(
            p.cells_near([0., 0.], 9.).unwrap(),
            vec![CellCoord { x: -1, z: -1 }]
        );
        assert!(p.cells_near([0., 0.], -1.).is_err());
    }

    #[test]
    fn world_index_round_trips_and_rejects_invalid_records() {
        let mut p = WorldPartition::new(32.5).unwrap();
        p.insert(8, bounds([-100.25, 1.], [-20., 75.])).unwrap();
        p.insert(2, bounds([0., 0.], [1., 1.])).unwrap();
        let text = p.encode().unwrap();
        assert_eq!(WorldPartition::decode(&text).unwrap(), p);
        assert_eq!(
            WorldPartition::decode(&text).unwrap().encode().unwrap(),
            text
        );
        assert!(WorldPartition::decode(&(text + "item 2 0 0 1 1\n")).is_err());
        assert!(
            WorldPartition::decode("gana-world-index 1\ncell-size 1\nitem 1 NaN 0 1 1\n").is_err()
        );
        let wide = WorldPartition::decode("gana-world-index 1\ncell-size 1\nitem 1 0 0 100000 1\n")
            .unwrap();
        assert_eq!(
            wide.query(bounds([99999., 0.], [99999., 1.])).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn streaming_codec_handles_small_buffers_and_propagates_io_errors() {
        let text = b"gana-world-index 1\r\ncell-size 10\r\nitem 1 0 0 2 2\r\n";
        let reader = std::io::BufReader::with_capacity(1, Cursor::new(text));
        let index = WorldPartition::read_from(reader).unwrap();
        let mut bytes = Vec::new();
        index.write_to(&mut bytes).unwrap();
        assert_eq!(
            WorldPartition::read_from(Cursor::new(bytes)).unwrap(),
            index
        );
        let invalid = b"gana-world-index 1\ncell-size 10\n\xff\n";
        assert!(WorldPartition::read_from(Cursor::new(invalid)).is_err());
        struct FailingWriter;
        impl Write for FailingWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("write failed"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(index.write_to(FailingWriter).is_err());
    }

    #[test]
    fn scene_refresh_tracks_parent_moves_additions_and_removals_atomically() {
        let object = |id, parent, x| SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 0.],
                ..Default::default()
            },
        };
        let mut scene = Scene {
            objects: vec![
                object(1, None, 0.),
                object(2, Some(1), 2.),
                object(3, None, 20.),
            ],
            ..Default::default()
        };
        let mut index = WorldPartition::from_scene_cached(&scene, 10.).unwrap();
        let unchanged = index.refresh_from_scene(&scene).unwrap();
        assert_eq!(
            (
                unchanged.unchanged,
                unchanged.bounds_reused,
                unchanged.bounds_computed
            ),
            (3, 3, 0)
        );
        index.insert(1, bounds([100., 100.], [101., 101.])).unwrap();
        assert!(index.remove(2));
        let restored = index.refresh_from_scene(&scene).unwrap();
        assert_eq!(
            (
                restored.bounds_reused,
                restored.bounds_computed,
                restored.added,
                restored.moved
            ),
            (1, 2, 1, 1)
        );
        assert_eq!(index, WorldPartition::from_scene(&scene, 10.).unwrap());
        scene.objects[0].transform.position[0] = 30.;
        scene.objects.pop();
        scene.objects.push(object(4, None, 50.));
        assert_eq!(
            index.refresh_from_scene(&scene).unwrap(),
            WorldPartitionUpdate {
                added: 1,
                moved: 2,
                removed: 1,
                unchanged: 0,
                bounds_reused: 0,
                bounds_computed: 3,
            }
        );
        assert_eq!(index, WorldPartition::from_scene(&scene, 10.).unwrap());
        let valid = index.encode().unwrap();
        scene.objects[0].parent = Some(2);
        assert!(index.refresh_from_scene(&scene).is_err());
        assert_eq!(index.encode().unwrap(), valid);
        scene.objects[0].parent = None;
        scene.objects[0].mesh = Some(u64::MAX);
        assert!(index.refresh_from_scene(&scene).is_err());
        assert_eq!(index.encode().unwrap(), valid);
    }

    #[test]
    fn cached_bounds_follow_collider_and_mesh_changes() {
        use crate::{BoxCollider, Mesh, MeshAsset};
        let mut scene = Scene::default();
        for id in 1..=2 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform::default(),
            });
        }
        let mut index = WorldPartition::from_scene_cached(&scene, 10.).unwrap();
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [5., 1., 3.],
            trigger: false,
            body: None,
        });
        let update = index.refresh_from_scene(&scene).unwrap();
        assert_eq!(
            (update.bounds_reused, update.bounds_computed, update.moved),
            (1, 1, 1)
        );
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [8., 0., 0.], [0., 0., 8.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Larger".into(), mesh).unwrap())
            .unwrap();
        scene.objects[1].mesh = Some(mesh);
        let update = index.refresh_from_scene(&scene).unwrap();
        assert_eq!(
            (update.bounds_reused, update.bounds_computed, update.moved),
            (1, 1, 1)
        );
        assert_eq!(index, WorldPartition::from_scene(&scene, 10.).unwrap());
        scene.assets[0].mesh = std::sync::Arc::new(
            Mesh::new(
                vec![[0., 0., 0.], [16., 0., 0.], [0., 0., 16.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        );
        let update = index.refresh_from_scene(&scene).unwrap();
        assert_eq!(
            (update.bounds_reused, update.bounds_computed, update.moved),
            (1, 1, 1)
        );
        assert_eq!(index, WorldPartition::from_scene(&scene, 10.).unwrap());
    }

    #[test]
    #[ignore = "synthetic scene bounds refresh benchmark"]
    fn benchmark_scene_bounds_refresh_against_rebuild() {
        use std::time::{Duration, Instant};
        let mut scene = Scene::default();
        for id in 1..=50_000 {
            let x = ((id - 1) % 250) as f32 * 4.;
            let z = ((id - 1) / 250) as f32 * 4.;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Object {id}"),
                transform: Transform {
                    position: [x, 0., z],
                    ..Default::default()
                },
            });
        }
        let mut index = WorldPartition::from_scene_cached(&scene, 128.).unwrap();
        let mut refresh = Duration::ZERO;
        let mut rebuild = Duration::ZERO;
        for step in 0..10 {
            scene.objects[step].transform.position[0] += 1.;
            let start = Instant::now();
            let update = index.refresh_from_scene(&scene).unwrap();
            refresh += start.elapsed();
            assert_eq!((update.bounds_reused, update.bounds_computed), (49_999, 1));
            let start = Instant::now();
            let full = WorldPartition::from_scene(&scene, 128.).unwrap();
            rebuild += start.elapsed();
            assert_eq!(index, full);
        }
        println!(
            "Scene bounds 50000 objects 10 sparse edits: refresh {refresh:?}, rebuild {rebuild:?}"
        );
    }

    #[test]
    fn scene_partition_uses_composed_object_transforms() {
        let scene = Scene {
            objects: vec![
                SceneObject {
                    id: 1,
                    parent: None,
                    mesh: None,
                    material: None,
                    name: "Root".into(),
                    transform: Transform {
                        position: [10., 0., 0.],
                        ..Default::default()
                    },
                },
                SceneObject {
                    id: 2,
                    parent: Some(1),
                    mesh: None,
                    material: None,
                    name: "Child".into(),
                    transform: Transform {
                        position: [2., 0., 0.],
                        ..Default::default()
                    },
                },
            ],
            ..Default::default()
        };
        let index = WorldPartition::from_scene(&scene, 10.).unwrap();
        assert_eq!(
            index.query(bounds([11.8, -0.1], [12.2, 0.1])).unwrap(),
            vec![2]
        );
        assert_eq!(
            index.query(bounds([9.8, -0.1], [10.2, 0.1])).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn queries_deduplicate_filter_and_move_items_atomically() {
        let mut p = WorldPartition::new(10.).unwrap();
        p.insert(2, bounds([-2., -2.], [12., 12.])).unwrap();
        p.insert(1, bounds([1., 1.], [2., 2.])).unwrap();
        assert_eq!(p.query(bounds([0., 0.], [5., 5.])).unwrap(), vec![1, 2]);
        assert!(p.query(bounds([8., 8.], [9., 9.])).unwrap().contains(&2));
        assert!(p
            .insert(
                2,
                PartitionBounds {
                    min: [f64::NAN, 0.],
                    max: [1., 1.]
                }
            )
            .is_err());
        assert!(p.bounds(2).is_some());
        p.insert(2, bounds([100., 100.], [101., 101.])).unwrap();
        assert_eq!(p.query(bounds([0., 0.], [5., 5.])).unwrap(), vec![1]);
        assert!(p.remove(1));
        assert!(!p.remove(1));
        assert_eq!(p.occupied_cells().count(), 1);
    }

    #[test]
    fn wide_bounds_use_sparse_storage_and_preserve_queries_and_cell_order() {
        let mut p = WorldPartition::new(1.).unwrap();
        p.insert(1, bounds([-100000., -100000.], [100000., 100000.]))
            .unwrap();
        p.insert(2, bounds([-1., -1.], [1., 1.])).unwrap();
        assert_eq!(p.cells.len(), 9);
        assert_eq!(p.wide_items.len(), 1);
        assert_eq!(p.query(bounds([0., 0.], [0., 0.])).unwrap(), vec![1, 2]);
        assert_eq!(
            p.query(bounds([99999., 99999.], [99999., 99999.])).unwrap(),
            vec![1]
        );
        assert_eq!(p.cells_near([0., 0.], 1.).unwrap().len(), 9);
        assert_eq!(
            p.occupied_cells().take(2).collect::<Vec<_>>(),
            vec![
                CellCoord {
                    x: -100000,
                    z: -100000
                },
                CellCoord {
                    x: -100000,
                    z: -99999
                }
            ]
        );
        p.insert(1, bounds([3., 3.], [3., 3.])).unwrap();
        assert!(p.wide_items.is_empty());
        assert_eq!(p.occupied_cells().count(), 10);
        assert_eq!(
            p.query(bounds([99999., 99999.], [99999., 99999.])).unwrap(),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn overlapping_sparse_spans_merge_and_queries_can_cross_coordinate_edges() {
        let mut p = WorldPartition::new(1.).unwrap();
        p.insert(1, bounds([-32., -32.], [32., 32.])).unwrap();
        p.insert(2, bounds([0., 0.], [64., 64.])).unwrap();
        p.insert(3, bounds([0., 0.], [1., 1.])).unwrap();
        let cells: Vec<_> = p.occupied_cells().collect();
        assert!(cells.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(cells.len(), 65 * 65 * 2 - 33 * 33);
        assert_eq!(
            p.cells_near([0., 0.], 0.).unwrap(),
            vec![CellCoord { x: 0, z: 0 }]
        );
        assert_eq!(
            p.query(bounds([-1e20, -1e20], [1e20, 1e20])).unwrap(),
            vec![1, 2, 3]
        );
        assert!(p
            .query(bounds([1e20, 1e20], [2e20, 2e20]))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn wide_hierarchy_matches_linear_queries_and_invalidates_on_edits() {
        let mut p = WorldPartition::new(0.1).unwrap();
        for id in 1..=256 {
            let x = ((id - 1) % 16) as f64 * 15. - 120.;
            let z = ((id - 1) / 16) as f64 * 15. - 120.;
            p.insert(id, bounds([x, z], [x + 6.5, z + 6.5])).unwrap();
        }
        for i in 0..100 {
            let x = (i * 37 % 250) as f64 - 120.;
            let z = (i * 71 % 250) as f64 - 120.;
            let search = bounds([x, z], [x + 4., z + 4.]);
            let linear: Vec<_> = p
                .items
                .iter()
                .filter_map(|(&id, &b)| b.intersects(search).then_some(id))
                .collect();
            assert_eq!(p.query(search).unwrap(), linear);
            let cell = p.cell_at([x, z]).unwrap();
            let occupied = p.items.values().any(|&b| {
                let (min, max) = p.span(b).unwrap();
                min.x <= cell.x && cell.x <= max.x && min.z <= cell.z && cell.z <= max.z
            });
            assert_eq!(p.cells_near([x, z], 0.).unwrap().contains(&cell), occupied);
        }
        assert!(p.wide_index.get().is_some());
        let clone = p.clone();
        assert_eq!(p, clone);
        p.insert(1, bounds([500., 500.], [507., 507.])).unwrap();
        assert_eq!(
            p.query(bounds([501., 501.], [502., 502.])).unwrap(),
            vec![1]
        );
        assert!(p.remove(1));
        assert!(p
            .query(bounds([501., 501.], [502., 502.]))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn wide_moves_refit_and_preserve_exact_queries() {
        let mut p = WorldPartition::new(1.).unwrap();
        for id in 1..=128 {
            let x = id as f64 * 1000.;
            p.insert(id, bounds([x, 0.], [x + 65., 65.])).unwrap();
        }
        p.query(bounds([1000., 0.], [1001., 1.])).unwrap();
        p.insert(1, bounds([1001., 0.], [1066., 65.])).unwrap();
        assert!(p.wide_index.get().is_some());
        assert_eq!(p.query(bounds([1066., 0.], [1066., 1.])).unwrap(), vec![1]);
        for id in (2..=128).step_by(2) {
            let x = (130 - id) as f64 * 1000.;
            p.insert(id, bounds([x, 0.], [x + 65., 65.])).unwrap();
        }
        assert!(
            p.wide_index.get().is_none(),
            "degraded hierarchy should be rebuilt"
        );
        for id in 1..=128 {
            let x = id as f64 * 1000.;
            let search = bounds([x, 0.], [x + 66., 65.]);
            let expected: Vec<_> = p
                .items
                .iter()
                .filter_map(|(&id, &b)| b.intersects(search).then_some(id))
                .collect();
            assert_eq!(p.query(search).unwrap(), expected);
        }
    }

    #[test]
    #[ignore = "synthetic wide-bound edit benchmark"]
    fn benchmark_wide_refits_against_rebuilds() {
        use std::time::Instant;
        let mut p = WorldPartition::new(1.).unwrap();
        for id in 1..=10_000 {
            let x = ((id - 1) % 100) as f64 * 256.;
            let z = ((id - 1) / 100) as f64 * 256.;
            p.insert(id, bounds([x, z], [x + 65., z + 65.])).unwrap();
        }
        let search = bounds([0., 0.], [70., 70.]);
        p.query(search).unwrap();
        let start = Instant::now();
        for id in 1..=50 {
            let old = p.bounds(id).unwrap();
            p.insert(
                id,
                bounds([old.min[0] + 1., old.min[1]], [old.max[0] + 1., old.max[1]]),
            )
            .unwrap();
        }
        let refit = start.elapsed();
        assert!(p.wide_index.get().is_some());
        let start = Instant::now();
        for _ in 0..50 {
            std::hint::black_box(WideBoundsTree::build(&p.items, &p.wide_items));
        }
        let rebuild = start.elapsed();
        let expected: Vec<_> = p
            .items
            .iter()
            .filter_map(|(&id, &b)| b.intersects(search).then_some(id))
            .collect();
        assert_eq!(p.query(search).unwrap(), expected);
        println!("Wide index 10000 items 50 edits: refit {refit:?}, rebuild {rebuild:?}");
    }

    #[test]
    #[ignore = "synthetic wide-bound query benchmark"]
    fn benchmark_wide_hierarchy_against_linear_scan() {
        use std::time::Instant;
        let mut p = WorldPartition::new(1.).unwrap();
        for id in 1..=40_000 {
            let x = ((id - 1) % 200) as f64 * 256.;
            let z = ((id - 1) / 200) as f64 * 256.;
            p.insert(id, bounds([x, z], [x + 65., z + 65.])).unwrap();
        }
        let queries: Vec<_> = (0..1000)
            .map(|i| {
                let x = (i * 73 % 200) as f64 * 256. + 20.;
                let z = (i * 113 % 200) as f64 * 256. + 20.;
                bounds([x, z], [x + 1., z + 1.])
            })
            .collect();
        let start = Instant::now();
        p.query(queries[0]).unwrap();
        let cold = start.elapsed();
        let start = Instant::now();
        let indexed: Vec<_> = queries.iter().map(|&q| p.query(q).unwrap()).collect();
        let indexed_time = start.elapsed();
        let start = Instant::now();
        let linear: Vec<Vec<_>> = queries
            .iter()
            .map(|&q| {
                p.items
                    .iter()
                    .filter_map(|(&id, &b)| b.intersects(q).then_some(id))
                    .collect()
            })
            .collect();
        let linear_time = start.elapsed();
        assert_eq!(indexed, linear);
        println!("Wide index 40000 items 1000 queries: cold {cold:?}, indexed {indexed_time:?}, linear {linear_time:?}");
    }

    #[test]
    #[ignore = "large synthetic index scale check"]
    fn index_round_trips_beyond_legacy_item_and_byte_limits() {
        let mut partition = WorldPartition::new(1.).unwrap();
        let extent = bounds([0.1, 0.1], [0.2, 0.2]);
        for id in 1..=700_000 {
            partition.insert(id, extent).unwrap();
        }
        let text = partition.encode().unwrap();
        assert!(text.len() > MAX_WORLD_INDEX_BYTES);
        let loaded = WorldPartition::decode(&text).unwrap();
        assert_eq!(loaded.items.len(), 700_000);
        assert_eq!(loaded.query(extent).unwrap().len(), 700_000);
    }
}
