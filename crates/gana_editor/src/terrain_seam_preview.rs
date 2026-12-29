//! Shared border normals for aligned terrain instances in the editor.
use gana_core::{
    Scene, SceneObject, TerrainAsset, TerrainEdgeNormalSet, TerrainHeightSnapshot, TerrainSeamBake,
    TerrainSeamNormalSets, TerrainSeamPublisher, TerrainSeamSetup,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Condvar, Mutex,
};

#[derive(Clone, PartialEq, Eq)]
struct Placement {
    position: [u32; 3],
    dimensions: [usize; 2],
    spacing: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ObjectInput {
    index: usize,
    id: u64,
    mesh: Option<u64>,
    parent: Option<u64>,
    transform: [u32; 9],
}

impl ObjectInput {
    fn from_object((index, object): (usize, &SceneObject)) -> Self {
        let t = &object.transform;
        let components = [t.position, t.rotation, t.scale];
        Self {
            index,
            id: object.id,
            mesh: object.mesh,
            parent: object.parent,
            transform: std::array::from_fn(|i| components[i / 3][i % 3].to_bits()),
        }
    }
}

/// Compare borrowed scene data before allocating placement maps on idle frames.
struct TerrainInputs {
    fields: Vec<(u64, TerrainHeightSnapshot)>,
    meshes: HashMap<u64, usize>,
    objects: Vec<ObjectInput>,
    bindings: HashMap<u64, (usize, usize)>,
}

impl TerrainInputs {
    fn capture(scene: &Scene) -> Self {
        let fields: Vec<_> = scene
            .terrains
            .iter()
            .map(|t| (t.mesh, t.field.height_snapshot()))
            .collect();
        let meshes: HashMap<_, _> = fields
            .iter()
            .enumerate()
            .map(|(i, (id, _))| (*id, i))
            .collect();
        let objects: Vec<_> = scene
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.mesh.is_some_and(|m| meshes.contains_key(&m)))
            .map(ObjectInput::from_object)
            .collect();
        let bindings = objects
            .iter()
            .map(|o| (o.id, (o.index, meshes[&o.mesh.unwrap()])))
            .collect();
        Self {
            fields,
            meshes,
            objects,
            bindings,
        }
    }

    fn matches_heights(&self, scene: &Scene) -> bool {
        self.fields.len() == scene.terrains.len()
            && self
                .fields
                .iter()
                .zip(&scene.terrains)
                .all(|((_, heights), field)| heights.matches_field(&field.field))
    }

    fn matches_layout(&self, scene: &Scene) -> bool {
        if self.meshes.is_empty() && scene.terrains.is_empty() {
            return true;
        }
        self.fields.len() == scene.terrains.len()
            && self
                .fields
                .iter()
                .zip(&scene.terrains)
                .all(|((id, snapshot), field)| {
                    *id == field.mesh && snapshot.dimensions() == field.field.dimensions()
                })
            && self.objects.iter().copied().eq(scene
                .objects
                .iter()
                .enumerate()
                .filter(|(_, o)| o.mesh.is_some_and(|m| self.meshes.contains_key(&m)))
                .map(ObjectInput::from_object))
    }

    #[cfg(test)]
    fn matches(&self, scene: &Scene) -> bool {
        self.matches_layout(scene) && self.matches_heights(scene)
    }

    fn tile<'a>(&self, scene: &'a Scene, id: u64) -> Option<(&'a SceneObject, &'a TerrainAsset)> {
        let &(object, field) = self.bindings.get(&id)?;
        Some((scene.objects.get(object)?, scene.terrains.get(field)?))
    }

    /// Sculpting can replace mesh IDs while preserving the terrain grid.
    fn same_placements(&self, other: &Self) -> bool {
        self.objects.len() == other.objects.len()
            && self.objects.iter().zip(&other.objects).all(|(a, b)| {
                a.index == b.index
                    && a.id == b.id
                    && a.parent == b.parent
                    && a.transform == b.transform
                    && self.fields[self.bindings[&a.id].1].1.dimensions()
                        == other.fields[other.bindings[&b.id].1].1.dimensions()
            })
    }
}

#[derive(Clone, Copy)]
struct TileBounds {
    id: u64,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl TileBounds {
    fn from_placement(id: u64, placement: &Placement) -> Self {
        let spacing = f64::from(f32::from_bits(placement.spacing));
        let extent = placement.dimensions.map(|n| (n - 1) as f64 * spacing * 0.5);
        let center = [0, 2].map(|i| f64::from(f32::from_bits(placement.position[i])));
        Self {
            id,
            lo: std::array::from_fn(|i| center[i] - extent[i]),
            hi: std::array::from_fn(|i| center[i] + extent[i]),
        }
    }

    fn overlaps(self, other: Self, epsilon: f64) -> bool {
        (0..2).all(|i| self.lo[i] <= other.hi[i] + epsilon && other.lo[i] <= self.hi[i] + epsilon)
    }

    fn touches(self, other: Self, spacing: f64) -> bool {
        let aligned = |i: usize| {
            let offset = (self.lo[i] - other.lo[i]) / spacing;
            (offset.round() - offset).abs() <= 0.001
        };
        let overlap: [f64; 2] =
            std::array::from_fn(|i| self.hi[i].min(other.hi[i]) - self.lo[i].max(other.lo[i]));
        let epsilon = spacing * 0.001;
        aligned(0)
            && aligned(1)
            && overlap.iter().all(|&v| v >= -epsilon)
            && !(overlap[0] > epsilon && overlap[1] > epsilon)
    }
}

/// A temporary bounds hierarchy used only when terrain placement changes.
struct TileIndex {
    lo: [f64; 2],
    hi: [f64; 2],
    children: Option<Box<[TileIndex; 2]>>,
    leaves: Vec<TileBounds>,
}

impl TileIndex {
    fn build(tiles: &mut [TileBounds], cancelled: &impl Fn() -> bool) -> Option<Self> {
        if cancelled() {
            return None;
        }
        let lo =
            std::array::from_fn(|i| tiles.iter().map(|t| t.lo[i]).fold(f64::INFINITY, f64::min));
        let hi = std::array::from_fn(|i| {
            tiles
                .iter()
                .map(|t| t.hi[i])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        if tiles.len() <= 8 {
            return Some(Self {
                lo,
                hi,
                children: None,
                leaves: tiles.to_vec(),
            });
        }
        let axis = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
        let mid = tiles.len() / 2;
        tiles.select_nth_unstable_by(mid, |a, b| {
            (a.lo[axis] + a.hi[axis])
                .total_cmp(&(b.lo[axis] + b.hi[axis]))
                .then(a.id.cmp(&b.id))
        });
        let (left, right) = tiles.split_at_mut(mid);
        Some(Self {
            lo,
            hi,
            children: Some(Box::new([
                Self::build(left, cancelled)?,
                Self::build(right, cancelled)?,
            ])),
            leaves: Vec::new(),
        })
    }

    fn query(&self, tile: TileBounds, spacing: f64, visit: &mut impl FnMut(u64)) {
        let bounds = TileBounds {
            id: 0,
            lo: self.lo,
            hi: self.hi,
        };
        if !bounds.overlaps(tile, spacing * 0.001) {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.query(tile, spacing, visit);
            }
        } else {
            for &other in &self.leaves {
                if other.id > tile.id && tile.touches(other, spacing) {
                    visit(other.id);
                }
            }
        }
    }
}

fn discover_neighbors(placements: &BTreeMap<u64, Placement>) -> BTreeMap<u64, Vec<u64>> {
    discover_neighbors_cancellable(placements, || false).unwrap()
}

type Neighbors = BTreeMap<u64, Vec<u64>>;

fn discover_neighbors_cancellable(
    placements: &BTreeMap<u64, Placement>,
    cancelled: impl Fn() -> bool,
) -> Option<Neighbors> {
    let mut groups: BTreeMap<u32, Vec<TileBounds>> = BTreeMap::new();
    for (&id, placement) in placements {
        if cancelled() {
            return None;
        }
        groups
            .entry(placement.spacing)
            .or_default()
            .push(TileBounds::from_placement(id, placement));
    }
    let mut neighbors: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (spacing, mut tiles) in groups {
        let index = TileIndex::build(&mut tiles, &cancelled)?;
        let spacing = f64::from(f32::from_bits(spacing));
        for tile in tiles {
            if cancelled() {
                return None;
            }
            index.query(tile, spacing, &mut |other| {
                neighbors.entry(tile.id).or_default().push(other);
                neighbors.entry(other).or_default().push(tile.id);
            });
        }
    }
    for ids in neighbors.values_mut() {
        ids.sort_unstable();
    }
    Some(neighbors)
}

#[derive(Default)]
struct DiscoveryRequest {
    pending: Option<(u64, Arc<BTreeMap<u64, Placement>>)>,
    closed: bool,
}

#[derive(Default)]
struct DiscoveryShared {
    generation: AtomicU64,
    request: Mutex<DiscoveryRequest>,
    ready: Condvar,
}

/// One worker handles the latest placement snapshot. Older requests are cancelled.
struct DiscoveryWorker {
    shared: Arc<DiscoveryShared>,
    results: mpsc::Receiver<(u64, Neighbors)>,
}

impl DiscoveryWorker {
    fn start() -> std::io::Result<Self> {
        let shared = Arc::new(DiscoveryShared::default());
        let worker = shared.clone();
        let (send, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("terrain-neighbors".into())
            .spawn(move || loop {
                let mut request = worker.request.lock().unwrap();
                while request.pending.is_none() && !request.closed {
                    request = worker.ready.wait(request).unwrap();
                }
                if request.closed {
                    break;
                }
                let (generation, placements) = request.pending.take().unwrap();
                drop(request);
                let cancelled = || worker.generation.load(Ordering::Acquire) != generation;
                if let Some(neighbors) = discover_neighbors_cancellable(&placements, cancelled) {
                    if !cancelled() && send.send((generation, neighbors)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { shared, results })
    }

    fn request(&self, placements: Option<Arc<BTreeMap<u64, Placement>>>) {
        let mut request = self.shared.request.lock().unwrap();
        let generation = self
            .shared
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        request.pending = placements.map(|p| (generation, p));
        self.shared.ready.notify_one();
    }

    fn latest(&self) -> Result<Option<Neighbors>, mpsc::TryRecvError> {
        let generation = self.shared.generation.load(Ordering::Acquire);
        let mut latest = None;
        loop {
            match self.results.try_recv() {
                Ok((g, n)) => {
                    if g == generation {
                        latest = Some(n);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(latest),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for DiscoveryWorker {
    fn drop(&mut self) {
        let mut request = self.shared.request.lock().unwrap();
        request.closed = true;
        request.pending = None;
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.ready.notify_one();
    }
}

struct SeamBudget {
    capture: usize,
    alignment: usize,
    pairs: usize,
    finalize: usize,
    samples: usize,
    publish: usize,
}

impl Default for SeamBudget {
    fn default() -> Self {
        Self {
            capture: 16,
            alignment: 32,
            pairs: 128,
            finalize: 128,
            samples: 1024,
            publish: 16,
        }
    }
}

struct SeamJob {
    ids: Vec<u64>,
    captured: usize,
    setup: Option<TerrainSeamSetup>,
    bake: Option<TerrainSeamBake>,
    publisher: Option<TerrainSeamPublisher>,
}

impl SeamJob {
    fn new(ids: Vec<u64>) -> Result<Self, String> {
        let setup = TerrainSeamSetup::begin_capture(ids.len())?;
        Ok(Self {
            ids,
            captured: 0,
            setup: Some(setup),
            bake: None,
            publisher: None,
        })
    }

    fn advance(
        &mut self,
        scene: &Scene,
        inputs: &TerrainInputs,
        budget: &mut SeamBudget,
    ) -> Result<Option<TerrainSeamNormalSets>, String> {
        if let Some(setup) = &mut self.setup {
            while self.captured < self.ids.len() && budget.capture > 0 {
                let (object, asset) = inputs
                    .tile(scene, self.ids[self.captured])
                    .ok_or("Terrain removed")?;
                setup.capture_tile(object, asset)?;
                self.captured += 1;
                budget.capture -= 1;
            }
            if self.captured < self.ids.len() {
                return Ok(None);
            }
            let before = setup.remaining_alignment_tiles();
            let done = setup.alignment_step(budget.alignment)?;
            budget.alignment -= before - setup.remaining_alignment_tiles();
            if !done {
                return Ok(None);
            }
            let before = setup.remaining_pairs();
            let done = setup.step(budget.pairs)?;
            budget.pairs -= before - setup.remaining_pairs();
            if !done {
                return Ok(None);
            }
            let before = setup.remaining_finalize_pairs();
            let done = setup.finalize_step(budget.finalize)?;
            budget.finalize -= before - setup.remaining_finalize_pairs();
            if !done {
                return Ok(None);
            }
            self.bake = Some(self.setup.take().unwrap().finish()?);
        }
        if let Some(bake) = &mut self.bake {
            let before = bake.remaining_samples();
            let done = bake.step(budget.samples)?;
            budget.samples -= before - bake.remaining_samples();
            if !done {
                return Ok(None);
            }
            self.publisher = Some(self.bake.take().unwrap().into_shared_publisher()?);
        }
        if let Some(publisher) = &mut self.publisher {
            let before = publisher.remaining_tiles();
            let done = publisher.step(budget.publish);
            budget.publish -= before - publisher.remaining_tiles();
            if !done {
                return Ok(None);
            }
            return self.publisher.take().unwrap().finish().map(Some);
        }
        Ok(None)
    }
}

#[derive(Default)]
pub struct TerrainSeamPreview {
    inputs: Option<TerrainInputs>,
    placements: Arc<BTreeMap<u64, Placement>>,
    heights: BTreeMap<u64, TerrainHeightSnapshot>,
    neighbors: BTreeMap<u64, Vec<u64>>,
    normals: BTreeMap<u64, TerrainEdgeNormalSet>,
    pending: BTreeSet<u64>,
    jobs: BTreeMap<u64, SeamJob>,
    discovery: Option<DiscoveryWorker>,
}

impl TerrainSeamPreview {
    pub fn mesh_for(&self, id: u64) -> Option<u64> {
        let inputs = self.inputs.as_ref()?;
        let &(_, field) = inputs.bindings.get(&id)?;
        inputs.fields.get(field).map(|(mesh, _)| *mesh)
    }

    pub fn normals(&self, id: u64) -> Option<&TerrainEdgeNormalSet> {
        self.normals.get(&id)
    }

    #[cfg(test)]
    fn update(&mut self, scene: &Scene, visible: &BTreeSet<u64>) {
        self.update_with_budget(scene, visible, &mut SeamBudget::default());
    }

    pub fn update_viewport(&mut self, scene: &Scene, visible: &[usize]) {
        self.prepare(scene);
        if self.pending.is_empty() {
            return;
        }
        let visible = visible
            .iter()
            .filter_map(|&i| scene.objects.get(i).map(|o| o.id))
            .collect();
        self.advance(scene, &visible, &mut SeamBudget::default());
    }

    fn prepare(&mut self, scene: &Scene) {
        match &self.inputs {
            Some(inputs) if inputs.matches_layout(scene) => {
                if !inputs.matches_heights(scene) {
                    self.refresh_heights(scene);
                }
            }
            Some(_) => {
                let next = TerrainInputs::capture(scene);
                if self.inputs.as_ref().unwrap().same_placements(&next) {
                    self.rebind_inputs(scene, next);
                } else {
                    self.refresh_inputs(scene);
                }
            }
            None => self.refresh_inputs(scene),
        }
        self.poll_discovery();
    }

    fn rebind_inputs(&mut self, scene: &Scene, next: TerrainInputs) {
        let inputs = self.inputs.as_mut().unwrap();
        let changed: Vec<_> = next
            .bindings
            .iter()
            .filter_map(|(&id, &(_, field))| {
                let (_, previous) = inputs.bindings[&id];
                (self.placements.contains_key(&id)
                    && !inputs.fields[previous]
                        .1
                        .matches_field(&scene.terrains[field].field))
                .then(|| (id, next.fields[field].1.clone()))
            })
            .collect();
        inputs.objects.copy_from_slice(&next.objects);
        inputs.fields = next.fields;
        inputs.meshes = next.meshes;
        inputs.bindings = next.bindings;
        for (id, snapshot) in changed {
            self.invalidate_height(id, snapshot);
        }
    }

    fn refresh_heights(&mut self, scene: &Scene) {
        let inputs = self.inputs.as_mut().unwrap();
        let mut changed = vec![false; inputs.fields.len()];
        for (index, ((_, snapshot), field)) in
            inputs.fields.iter_mut().zip(&scene.terrains).enumerate()
        {
            if !snapshot.matches_field(&field.field) {
                *snapshot = field.field.height_snapshot();
                changed[index] = true;
            }
        }
        let affected: Vec<_> = inputs
            .bindings
            .iter()
            .filter_map(|(&id, &(_, field))| {
                (changed[field] && self.placements.contains_key(&id))
                    .then_some((id, inputs.fields[field].1.clone()))
            })
            .collect();
        for (id, snapshot) in affected {
            self.invalidate_height(id, snapshot);
        }
    }

    fn invalidate_height(&mut self, id: u64, snapshot: TerrainHeightSnapshot) {
        self.heights.insert(id, snapshot);
        for affected in
            std::iter::once(id).chain(self.neighbors.get(&id).into_iter().flatten().copied())
        {
            // Keep the last published border while a replacement is baked.
            self.jobs.remove(&affected);
            if self.neighbors.contains_key(&affected) {
                self.pending.insert(affected);
            }
        }
    }

    #[cfg(test)]
    fn update_with_budget(
        &mut self,
        scene: &Scene,
        visible: &BTreeSet<u64>,
        budget: &mut SeamBudget,
    ) {
        self.prepare(scene);
        self.advance(scene, visible, budget);
    }

    fn advance(&mut self, scene: &Scene, visible: &BTreeSet<u64>, budget: &mut SeamBudget) {
        if self.pending.is_empty() {
            return;
        }
        let mut work: Vec<_> = self
            .pending
            .iter()
            .filter(|id| visible.contains(id))
            .copied()
            .take(8)
            .collect();
        if work.len() < 8 {
            work.extend(
                self.pending
                    .iter()
                    .filter(|id| !visible.contains(id))
                    .copied()
                    .take(8 - work.len()),
            );
        }
        for id in work {
            if !self.jobs.contains_key(&id) {
                let mut ids = self.neighbors[&id].clone();
                ids.push(id);
                match SeamJob::new(ids) {
                    Ok(job) => {
                        self.jobs.insert(id, job);
                    }
                    Err(_) => {
                        self.normals.remove(&id);
                        self.pending.remove(&id);
                        continue;
                    }
                }
            }
            match self.jobs.get_mut(&id).unwrap().advance(
                scene,
                self.inputs.as_ref().unwrap(),
                budget,
            ) {
                Ok(Some(sets)) => {
                    if let Some(set) = sets.get(&id) {
                        self.normals.insert(id, set.clone());
                    } else {
                        self.normals.remove(&id);
                    }
                    self.jobs.remove(&id);
                    self.pending.remove(&id);
                }
                Ok(None) => {}
                Err(_) => {
                    self.normals.remove(&id);
                    self.jobs.remove(&id);
                    self.pending.remove(&id);
                }
            }
        }
    }
    fn refresh_inputs(&mut self, scene: &Scene) {
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, t)).collect();
        let mut tiles = BTreeMap::new();
        let mut placements = BTreeMap::new();
        for object in &scene.objects {
            let t = &object.transform;
            if object.parent.is_some()
                || t.rotation != [0.; 3]
                || t.scale != [1.; 3]
                || t.position[1] != 0.
                || !t.position.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let Some(field) = object.mesh.and_then(|m| fields.get(&m)).copied() else {
                continue;
            };
            let (w, d, spacing) = field.field.dimensions();
            placements.insert(
                object.id,
                Placement {
                    position: t.position.map(f32::to_bits),
                    dimensions: [w, d],
                    spacing: spacing.to_bits(),
                },
            );
            tiles.insert(object.id, (object, field));
        }
        if placements != *self.placements {
            let placements = Arc::new(placements);
            self.neighbors.clear();
            self.normals.clear();
            self.pending.clear();
            self.jobs.clear();
            self.heights.clear();
            let asynchronous = placements.len() >= 128;
            if asynchronous && self.discovery.is_none() {
                self.discovery = DiscoveryWorker::start().ok();
            }
            if let Some(worker) = self.discovery.as_ref().filter(|_| asynchronous) {
                worker.request(Some(placements.clone()));
            } else {
                if let Some(worker) = &self.discovery {
                    worker.request(None);
                }
                self.neighbors = discover_neighbors(&placements);
                self.pending.extend(self.neighbors.keys().copied());
            }
            self.placements = placements;
        }
        let changed: Vec<_> = tiles
            .iter()
            .filter_map(|(&id, (_, t))| {
                (!self
                    .heights
                    .get(&id)
                    .is_some_and(|h| h.matches_field(&t.field)))
                .then_some(id)
            })
            .collect();
        for id in changed {
            self.invalidate_height(id, tiles[&id].1.field.height_snapshot());
        }
        self.inputs = Some(TerrainInputs::capture(scene));
    }

    fn poll_discovery(&mut self) {
        if let Some(worker) = &self.discovery {
            match worker.latest() {
                Ok(Some(neighbors)) => {
                    self.neighbors = neighbors;
                    self.pending.extend(self.neighbors.keys().copied());
                }
                Ok(None) => {}
                Err(_) => {
                    self.discovery = None;
                    self.neighbors = discover_neighbors(&self.placements);
                    self.pending.extend(self.neighbors.keys().copied());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual terrain sculpt rebinding timing"]
    fn benchmark_sculpt_rebinding() {
        use std::{hint::black_box, time::Instant};
        let map = gana_core::TiledHeightmap::decode(b"P5\n3 3\n255\n\0\0\0\0\0\0\0\0\0").unwrap();
        let mut original = Scene::default();
        original.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let template = original.objects[0].clone();
        original.objects = (0..4096)
            .map(|i| {
                let mut object = template.clone();
                object.id = i + 1;
                object.transform.position[0] = i as f32 * 4.;
                object
            })
            .collect();
        let mut edited = original.clone();
        edited
            .sculpt_terrain_tiles(
                &[1],
                [0., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 0.5,
                    strength: 1.,
                },
            )
            .unwrap();
        let mut full = TerrainSeamPreview::default();
        let mut reuse = TerrainSeamPreview::default();
        full.refresh_inputs(&original);
        reuse.refresh_inputs(&original);
        // Drain initial discovery before measuring input updates.
        std::thread::sleep(std::time::Duration::from_millis(100));
        full.poll_discovery();
        reuse.poll_discovery();
        let start = Instant::now();
        for i in 0_u32..10 {
            full.refresh_inputs(black_box(if i.is_multiple_of(2) {
                &edited
            } else {
                &original
            }));
        }
        let full_time = start.elapsed();
        let start = Instant::now();
        for i in 0_u32..10 {
            reuse.prepare(black_box(if i.is_multiple_of(2) {
                &edited
            } else {
                &original
            }));
        }
        eprintln!(
            "10 mesh rebindings: full {full_time:?}, reuse {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn height_edits_keep_layout_bindings_and_rebuild_only_neighbors() {
        let map = gana_core::TiledHeightmap::decode(
            b"P5\n7 3\n255\n\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        )
        .unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let visible = ids.iter().copied().collect();
        let mut preview = TerrainSeamPreview::default();
        preview.update(&scene, &visible);
        let bindings = preview.inputs.as_ref().unwrap().objects.as_ptr();
        let placements = preview.placements.clone();
        let untouched = preview.normals(ids[2]).unwrap().clone();
        scene
            .sculpt_terrain_tiles(
                &[ids[0]],
                [-2., 0.],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 0.5,
                    strength: 1.,
                },
            )
            .unwrap();
        preview.update(&scene, &visible);
        assert_eq!(bindings, preview.inputs.as_ref().unwrap().objects.as_ptr());
        assert!(Arc::ptr_eq(&placements, &preview.placements));
        assert!(untouched.shares_storage(preview.normals(ids[2]).unwrap()));
        let mut fresh = TerrainSeamPreview::default();
        fresh.update(&scene, &visible);
        for id in ids {
            assert_eq!(preview.normals(id), fresh.normals(id));
        }
    }

    #[test]
    fn terrain_inputs_detect_height_binding_and_index_changes() {
        let map =
            gana_core::TiledHeightmap::decode(b"P5\n5 3\n255\n\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0")
                .unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let inputs = TerrainInputs::capture(&scene);
        assert!(inputs.matches(&scene));
        let mut other = scene.objects[0].clone();
        other.id = 999;
        other.mesh = None;
        scene.objects.insert(0, other);
        assert!(!inputs.matches(&scene));
        let inputs = TerrainInputs::capture(&scene);
        scene.objects[0].transform.position[0] += 1.;
        assert!(inputs.matches(&scene));
        assert_eq!(inputs.tile(&scene, ids[0]).unwrap().0.id, ids[0]);
        scene.objects[1].transform.position[0] += 1.;
        assert!(!inputs.matches(&scene));
        scene.objects[1].transform.position[0] -= 1.;
        let inputs = TerrainInputs::capture(&scene);
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        assert!(!inputs.matches(&scene));
        let inputs = TerrainInputs::capture(&scene);
        scene.terrains.reverse();
        assert!(!inputs.matches(&scene));
    }

    #[test]
    #[ignore = "manual terrain input comparison timing"]
    fn benchmark_idle_terrain_inputs() {
        use std::{hint::black_box, time::Instant};
        let map = gana_core::TiledHeightmap::decode(b"P5\n3 3\n255\n\0\0\0\0\0\0\0\0\0").unwrap();
        let mut scene = Scene::default();
        scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let template = scene.objects[0].clone();
        scene.objects = (0..20480)
            .map(|i| {
                let mut object = template.clone();
                object.id = i + 1;
                if i >= 4096 {
                    object.mesh = None;
                }
                object
            })
            .collect();
        let inputs = TerrainInputs::capture(&scene);
        let start = Instant::now();
        for _ in 0..20 {
            black_box(TerrainInputs::capture(black_box(&scene)));
        }
        let capture = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            assert!(black_box(&inputs).matches(black_box(&scene)));
        }
        eprintln!(
            "20 iterations: capture {capture:?}, idle comparison {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn large_preview_discards_obsolete_discovery_and_publishes_latest() {
        use std::time::{Duration, Instant};
        let map = gana_core::TiledHeightmap::decode(b"P5\n3 3\n255\n\0\0\0\0\0\0\0\0\0").unwrap();
        let mut scene = Scene::default();
        scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let template = scene.objects[0].clone();
        scene.objects = (0..160)
            .map(|i| {
                let mut object = template.clone();
                object.id = i + 1;
                object.transform.position = [i as f32 * 2., 0., 0.];
                object
            })
            .collect();
        let visible = BTreeSet::new();
        let mut preview = TerrainSeamPreview::default();
        preview.update(&scene, &visible);
        assert!(preview.discovery.is_some());
        scene.objects[80].transform.position[2] = 20.;
        preview.update(&scene, &visible);
        let expected = discover_neighbors(&preview.placements);
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.neighbors != expected {
            assert!(Instant::now() < deadline, "discovery did not finish");
            std::thread::sleep(Duration::from_millis(1));
            preview.update(&scene, &visible);
        }
        assert!(!preview.neighbors.contains_key(&81));
        assert!(discover_neighbors_cancellable(&preview.placements, || true).is_none());
        scene.objects.truncate(2);
        preview.update(&scene, &visible);
        assert_eq!(preview.neighbors, discover_neighbors(&preview.placements));
    }

    fn placement(x: f32, z: f32, dimensions: [usize; 2], spacing: f32) -> Placement {
        Placement {
            position: [x.to_bits(), 0, z.to_bits()],
            dimensions,
            spacing: spacing.to_bits(),
        }
    }

    // The previous X-sorted sweep, retained as a correctness and timing baseline.
    fn sweep_neighbors(placements: &BTreeMap<u64, Placement>) -> BTreeMap<u64, Vec<u64>> {
        let mut bounds: Vec<_> = placements
            .iter()
            .map(|(&id, p)| {
                let s = f64::from(f32::from_bits(p.spacing));
                let x = f64::from(f32::from_bits(p.position[0]))
                    - (p.dimensions[0] - 1) as f64 * s * 0.5;
                let z = f64::from(f32::from_bits(p.position[2]))
                    - (p.dimensions[1] - 1) as f64 * s * 0.5;
                (
                    id,
                    x,
                    z,
                    x + (p.dimensions[0] - 1) as f64 * s,
                    z + (p.dimensions[1] - 1) as f64 * s,
                    s,
                )
            })
            .collect();
        bounds.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let mut result: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for (i, &(id, x, z, right, bottom, s)) in bounds.iter().enumerate() {
            for &(other, ox, oz, oright, obottom, os) in &bounds[i + 1..] {
                let epsilon = s * 0.001;
                if ox > right + epsilon {
                    break;
                }
                if s != os || oz > bottom + epsilon || obottom < z - epsilon {
                    continue;
                }
                let aligned = |a: f64, b: f64| (((a - b) / s).round() - (a - b) / s).abs() <= 0.001;
                if !aligned(x, ox) || !aligned(z, oz) {
                    continue;
                }
                let overlap_x = right.min(oright) - x.max(ox);
                let overlap_z = bottom.min(obottom) - z.max(oz);
                if overlap_x < -epsilon
                    || overlap_z < -epsilon
                    || (overlap_x > epsilon && overlap_z > epsilon)
                {
                    continue;
                }
                result.entry(id).or_default().push(other);
                result.entry(other).or_default().push(id);
            }
        }
        for ids in result.values_mut() {
            ids.sort_unstable();
        }
        result
    }

    #[test]
    fn indexed_discovery_matches_sweep_for_mixed_tiles_and_tolerances() {
        let mut placements = BTreeMap::new();
        for z in 0..20 {
            for x in 0..20 {
                let id = (z * 20 + x) as u64;
                let jitter = if id.is_multiple_of(17) { 0.0005 } else { 0. };
                placements.insert(
                    id,
                    placement(x as f32 * 4. + jitter, z as f32 * 4., [5, 5], 1.),
                );
            }
        }
        placements.insert(500, placement(1., 2., [3, 5], 1.));
        placements.insert(501, placement(0., 0., [5, 5], 2.));
        placements.insert(502, placement(4.1, 0., [5, 5], 1.));
        assert_eq!(
            discover_neighbors(&placements),
            sweep_neighbors(&placements)
        );
    }

    #[test]
    #[ignore = "manual terrain placement discovery timing"]
    fn benchmark_sparse_terrain_discovery() {
        use std::time::Instant;
        let placements = (0..4096)
            .map(|i| (i, placement(0., i as f32 * 16., [17, 17], 1.)))
            .collect();
        let start = Instant::now();
        let baseline = sweep_neighbors(&placements);
        let sweep = start.elapsed();
        let start = Instant::now();
        let indexed = discover_neighbors(&placements);
        let index = start.elapsed();
        assert_eq!(indexed, baseline);
        eprintln!("4096 vertical tiles: sweep {sweep:?}, indexed {index:?}");
    }

    #[test]
    #[ignore = "manual terrain seam preview timing"]
    fn benchmark_seam_preview_frame_budget() {
        use std::time::{Duration, Instant};
        let mut bytes = b"P5\n257 257\n255\n".to_vec();
        bytes.extend((0..257 * 257).map(|i| ((i / 257 + i % 257) % 256) as u8));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 129).unwrap();
        let visible = ids.into_iter().collect();
        for bounded in [false, true] {
            let mut preview = TerrainSeamPreview::default();
            let start = Instant::now();
            let mut longest = Duration::ZERO;
            let mut frames = 0;
            loop {
                let mut budget = if bounded {
                    SeamBudget::default()
                } else {
                    SeamBudget {
                        capture: usize::MAX,
                        alignment: usize::MAX,
                        pairs: usize::MAX,
                        finalize: usize::MAX,
                        samples: usize::MAX,
                        publish: usize::MAX,
                    }
                };
                let frame = Instant::now();
                preview.update_with_budget(&scene, &visible, &mut budget);
                longest = longest.max(frame.elapsed());
                frames += 1;
                if preview.pending.is_empty() {
                    break;
                }
                assert!(frames < 1000);
            }
            eprintln!(
                "bounded={bounded} frames={frames} longest={longest:?} total={:?}",
                start.elapsed()
            );
            assert_eq!(preview.normals.len(), visible.len());
        }
    }

    #[test]
    fn seam_work_is_budgeted_and_restarts_after_height_edits() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend((0..15).map(|v| v * 3));
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let visible = ids.iter().copied().collect();
        let mut preview = TerrainSeamPreview::default();
        let tiny = || SeamBudget {
            capture: 1,
            alignment: 1,
            pairs: 1,
            finalize: 1,
            samples: 1,
            publish: 1,
        };
        preview.update_with_budget(&scene, &visible, &mut tiny());
        assert!(!preview.jobs.is_empty());
        assert!(preview.normals(ids[0]).is_none());
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 2.,
                },
            )
            .unwrap();
        for _ in 0..100 {
            let mut budget = tiny();
            preview.update_with_budget(&scene, &visible, &mut budget);
            assert!(budget.capture <= 1 && budget.samples <= 1);
            if preview.pending.is_empty() {
                break;
            }
        }
        assert!(preview.pending.is_empty());
        let mut baseline = TerrainSeamPreview::default();
        baseline.update(&scene, &visible);
        let published = preview.normals(ids[0]).unwrap().clone();
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        preview.update_with_budget(&scene, &visible, &mut tiny());
        assert!(published.shares_storage(preview.normals(ids[0]).unwrap()));
        for id in ids {
            assert_eq!(baseline.normals(id), preview.normals(id));
        }
    }

    #[test]
    fn shared_normals_follow_edits_and_placement() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        for z in 0..3 {
            for x in 0..5 {
                bytes.push((x * x * 5 + z * 3) as u8);
            }
        }
        let map = gana_core::TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = Scene::default();
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        let visible = ids.iter().copied().collect();
        let mut preview = TerrainSeamPreview::default();
        preview.update(&scene, &visible);
        let a = preview.normals(ids[0]).unwrap().clone();
        let b = preview.normals(ids[1]).unwrap().clone();
        assert_eq!(a[&[2, 1]], b[&[0, 1]]);
        preview.update(&scene, &visible);
        assert!(a.shares_storage(preview.normals(ids[0]).unwrap()));
        scene
            .sculpt_terrain_tiles(
                &ids,
                [0.5, 0.5],
                gana_core::Brush {
                    mode: gana_core::BrushMode::Raise,
                    radius: 2.,
                    strength: 2.,
                },
            )
            .unwrap();
        preview.update(&scene, &visible);
        assert!(!a.shares_storage(preview.normals(ids[0]).unwrap()));
        assert_eq!(
            preview.normals(ids[0]).unwrap()[&[2, 1]],
            preview.normals(ids[1]).unwrap()[&[0, 1]]
        );
        scene.objects[1].transform.position[0] += 0.25;
        preview.update(&scene, &visible);
        assert!(preview.normals(ids[0]).is_none());
        assert!(preview.normals(ids[1]).is_none());
    }
}
