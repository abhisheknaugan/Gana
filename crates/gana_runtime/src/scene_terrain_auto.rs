//! Discover aligned terrain neighborhoods for runtime border normals.
use super::seam_signature_entry;
use gana_core::{Scene, TerrainHeightSnapshot, TerrainSeamSetup};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Condvar, Mutex,
};

type Signature = (u64, Option<u64>, Option<u64>, [u32; 9]);

#[derive(Clone, Copy)]
struct Bounds {
    id: u64,
    lo: [f64; 2],
    hi: [f64; 2],
}

impl Bounds {
    fn overlaps(self, other: Self, epsilon: f64) -> bool {
        (0..2).all(|i| self.lo[i] <= other.hi[i] + epsilon && other.lo[i] <= self.hi[i] + epsilon)
    }

    fn touches(self, other: Self, spacing: f64) -> bool {
        let epsilon = spacing * 0.001;
        let aligned = (0..2).all(|i| {
            let delta = (self.lo[i] - other.lo[i]) / spacing;
            (delta - delta.round()).abs() <= 0.001
        });
        let overlap: [f64; 2] =
            std::array::from_fn(|i| self.hi[i].min(other.hi[i]) - self.lo[i].max(other.lo[i]));
        aligned && self.overlaps(other, epsilon) && !(overlap[0] > epsilon && overlap[1] > epsilon)
    }
}

struct Index {
    bounds: Bounds,
    children: Option<Box<[Index; 2]>>,
    leaves: Vec<Bounds>,
}

impl Index {
    fn build(tiles: &mut [Bounds]) -> Self {
        let bounds = Bounds {
            id: 0,
            lo: std::array::from_fn(|i| {
                tiles.iter().map(|t| t.lo[i]).fold(f64::INFINITY, f64::min)
            }),
            hi: std::array::from_fn(|i| {
                tiles
                    .iter()
                    .map(|t| t.hi[i])
                    .fold(f64::NEG_INFINITY, f64::max)
            }),
        };
        if tiles.len() <= 8 {
            return Self {
                bounds,
                children: None,
                leaves: tiles.to_vec(),
            };
        }
        let axis = usize::from(bounds.hi[1] - bounds.lo[1] > bounds.hi[0] - bounds.lo[0]);
        let mid = tiles.len() / 2;
        tiles.select_nth_unstable_by(mid, |a, b| {
            (a.lo[axis] + a.hi[axis])
                .total_cmp(&(b.lo[axis] + b.hi[axis]))
                .then(a.id.cmp(&b.id))
        });
        let (left, right) = tiles.split_at_mut(mid);
        Self {
            bounds,
            children: Some(Box::new([Self::build(left), Self::build(right)])),
            leaves: Vec::new(),
        }
    }

    fn neighbors(&self, tile: Bounds, spacing: f64, visit: &mut impl FnMut(u64)) {
        if !self.bounds.overlaps(tile, spacing * 0.001) {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.neighbors(tile, spacing, visit);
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

pub(super) struct AutomaticSeams {
    fields: Vec<(u64, TerrainHeightSnapshot)>,
    meshes: HashSet<u64>,
    objects: Vec<Signature>,
}

impl AutomaticSeams {
    pub(super) fn capture(scene: &Scene) -> Self {
        let fields: Vec<_> = scene
            .terrains
            .iter()
            .map(|t| (t.mesh, t.field.height_snapshot()))
            .collect();
        let meshes: HashSet<_> = fields.iter().map(|f| f.0).collect();
        let objects = scene
            .objects
            .iter()
            .filter(|o| o.mesh.is_some_and(|m| meshes.contains(&m)))
            .map(seam_signature_entry)
            .collect();
        Self {
            fields,
            meshes,
            objects,
        }
    }

    pub(super) fn matches(&self, scene: &Scene) -> bool {
        self.fields.len() == scene.terrains.len()
            && self
                .fields
                .iter()
                .zip(&scene.terrains)
                .all(|((mesh, field), terrain)| {
                    *mesh == terrain.mesh && field.matches_field(&terrain.field)
                })
            && self.objects.iter().copied().eq(scene
                .objects
                .iter()
                .filter(|o| o.mesh.is_some_and(|m| self.meshes.contains(&m)))
                .map(seam_signature_entry))
    }

    /// An in-flight snapshot remains valid when the scene only adds terrain.
    /// Existing inputs must retain their bindings, placement and height storage.
    pub(super) fn is_extended_by(&self, scene: &Scene) -> bool {
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, &t.field)).collect();
        if fields.len() != scene.terrains.len()
            || !self.fields.iter().all(|(mesh, snapshot)| {
                fields
                    .get(mesh)
                    .is_some_and(|field| snapshot.matches_field(field))
            })
        {
            return false;
        }
        let mut objects = HashMap::new();
        for object in &scene.objects {
            if object.mesh.is_some_and(|mesh| self.meshes.contains(&mesh))
                && objects
                    .insert(object.id, seam_signature_entry(object))
                    .is_some()
            {
                return false;
            }
        }
        self.objects
            .iter()
            .all(|signature| objects.get(&signature.0) == Some(signature))
    }

    /// Capture only terrain data. Height samples retain their shared storage.
    pub(super) fn snapshot_scene(&self, scene: &Scene) -> Scene {
        Scene {
            objects: scene
                .objects
                .iter()
                .filter(|o| o.mesh.is_some_and(|m| self.meshes.contains(&m)))
                .cloned()
                .collect(),
            terrains: scene.terrains.clone(),
            ..Scene::default()
        }
    }

    /// Keep previously published groups where the remaining inputs are unchanged.
    pub(super) fn retain_unchanged_groups(
        &self,
        scene: &Scene,
        groups: &[Vec<u64>],
    ) -> Vec<Vec<u64>> {
        let signatures: HashMap<_, _> = self.objects.iter().map(|s| (s.0, *s)).collect();
        let old_fields: HashMap<_, _> =
            self.fields.iter().map(|(id, field)| (*id, field)).collect();
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, &t.field)).collect();
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .filter(|o| o.mesh.is_some_and(|m| self.meshes.contains(&m)))
            .map(|o| (o.id, o))
            .collect();
        groups
            .iter()
            .filter_map(|group| {
                let retained: Vec<_> = group
                    .iter()
                    .copied()
                    .filter(|id| {
                        let Some(object) = objects.get(id) else {
                            return false;
                        };
                        let Some(mesh) = object.mesh else {
                            return false;
                        };
                        signatures.get(id) == Some(&seam_signature_entry(object))
                            && old_fields
                                .get(&mesh)
                                .zip(fields.get(&mesh))
                                .is_some_and(|(old, field)| old.matches_field(field))
                    })
                    .collect();
                (retained.len() >= 2).then_some(retained)
            })
            .collect()
    }

    pub(super) fn discover(scene: &Scene, cancelled: &impl Fn() -> bool) -> Option<Vec<Vec<u64>>> {
        let fields: HashMap<_, _> = scene.terrains.iter().map(|t| (t.mesh, t)).collect();
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .filter(|o| o.mesh.is_some_and(|mesh| fields.contains_key(&mesh)))
            .map(|o| (o.id, o))
            .collect();
        let mut by_spacing = BTreeMap::<u32, Vec<Bounds>>::new();
        for object in &scene.objects {
            if cancelled() {
                return None;
            }
            let Some(terrain) = object.mesh.and_then(|m| fields.get(&m)) else {
                continue;
            };
            let field = &terrain.field;
            let t = &object.transform;
            if object.parent.is_some()
                || t.rotation != [0.; 3]
                || t.scale != [1.; 3]
                || t.position[1] != 0.
                || !t.position.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let (width, depth, spacing) = field.dimensions();
            let half = [width - 1, depth - 1].map(|n| n as f64 * f64::from(spacing) * 0.5);
            let center = [f64::from(t.position[0]), f64::from(t.position[2])];
            by_spacing
                .entry(spacing.to_bits())
                .or_default()
                .push(Bounds {
                    id: object.id,
                    lo: std::array::from_fn(|i| center[i] - half[i]),
                    hi: std::array::from_fn(|i| center[i] + half[i]),
                });
        }
        let mut neighbors = BTreeMap::<u64, Vec<u64>>::new();
        for (spacing, mut tiles) in by_spacing {
            if cancelled() {
                return None;
            }
            let index = Index::build(&mut tiles);
            for tile in tiles {
                if cancelled() {
                    return None;
                }
                index.neighbors(tile, f64::from(f32::from_bits(spacing)), &mut |other| {
                    neighbors.entry(tile.id).or_default().push(other);
                    neighbors.entry(other).or_default().push(tile.id);
                });
            }
        }
        let matches = |ids: &[u64]| {
            let selected: Vec<_> = ids
                .iter()
                .map(|id| {
                    let object = objects[id];
                    (object, fields[&object.mesh.unwrap()])
                })
                .collect();
            TerrainSeamSetup::heights_match(&selected).unwrap_or(false)
        };
        let mut visited = HashSet::new();
        let mut groups = Vec::new();
        for &start in neighbors.keys() {
            if cancelled() {
                return None;
            }
            if !visited.insert(start) {
                continue;
            }
            let mut pending = vec![start];
            let mut group = Vec::new();
            while let Some(id) = pending.pop() {
                group.push(id);
                for &other in &neighbors[&id] {
                    if visited.insert(other) {
                        pending.push(other);
                    }
                }
            }
            group.sort_unstable();
            if matches(&group) {
                groups.push(group);
                continue;
            }
            // A bad border should only exclude its incident tiles. Preserve
            // other connected neighborhoods in the same large terrain.
            let mut invalid = HashSet::new();
            for &id in &group {
                if cancelled() {
                    return None;
                }
                for &other in &neighbors[&id] {
                    if id < other && !matches(&[id, other]) {
                        invalid.insert(id);
                        invalid.insert(other);
                    }
                }
            }
            let mut retained = HashSet::new();
            for id in group {
                if cancelled() {
                    return None;
                }
                if invalid.contains(&id) || !retained.insert(id) {
                    continue;
                }
                let mut pending = vec![id];
                let mut component = Vec::new();
                while let Some(tile) = pending.pop() {
                    component.push(tile);
                    for &other in &neighbors[&tile] {
                        if !invalid.contains(&other) && retained.insert(other) {
                            pending.push(other);
                        }
                    }
                }
                component.sort_unstable();
                if component.len() > 1 && matches(&component) {
                    groups.push(component);
                }
            }
        }
        (!cancelled()).then_some(groups)
    }
}

#[derive(Default)]
struct Request {
    scene: Option<(u64, Scene)>,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    generation: AtomicU64,
    request: Mutex<Request>,
    ready: Condvar,
}

/// A single worker processes the latest terrain snapshot. Replaced requests
/// cancel work at discovery checkpoints and can never publish stale groups.
pub(super) struct DiscoveryWorker {
    shared: Arc<Shared>,
    results: mpsc::Receiver<(u64, Vec<Vec<u64>>)>,
    pending: bool,
}

impl DiscoveryWorker {
    pub(super) fn start() -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let (send, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("runtime-terrain-neighbors".into())
            .spawn(move || loop {
                let mut request = worker.request.lock().unwrap();
                while request.scene.is_none() && !request.closed {
                    request = worker.ready.wait(request).unwrap();
                }
                if request.closed {
                    break;
                }
                let (generation, scene) = request.scene.take().unwrap();
                drop(request);
                let cancelled = || worker.generation.load(Ordering::Acquire) != generation;
                if let Some(groups) = AutomaticSeams::discover(&scene, &cancelled) {
                    if !cancelled() && send.send((generation, groups)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            shared,
            results,
            pending: false,
        })
    }

    pub(super) fn request(&mut self, scene: Option<Scene>) {
        let mut request = self.shared.request.lock().unwrap();
        let generation = self
            .shared
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.pending = scene.is_some();
        request.scene = scene.map(|scene| (generation, scene));
        self.shared.ready.notify_one();
    }

    pub(super) fn poll(&mut self) -> Result<Option<Vec<Vec<u64>>>, mpsc::TryRecvError> {
        let generation = self.shared.generation.load(Ordering::Acquire);
        let mut latest = None;
        loop {
            match self.results.try_recv() {
                Ok((g, groups)) if g == generation => {
                    latest = Some(groups);
                    self.pending = false;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return Ok(latest),
                Err(error) => return Err(error),
            }
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
    }
}

impl Drop for DiscoveryWorker {
    fn drop(&mut self) {
        let mut request = self.shared.request.lock().unwrap();
        request.closed = true;
        request.scene = None;
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.ready.notify_one();
    }
}
