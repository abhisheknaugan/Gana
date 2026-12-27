//! Background preparation of render-only streamed HLOD proxies.
use crate::world::StreamedGame;
use gana_core::{CellCoord, Scene, SceneObject, WorldOrigin};
use gana_runtime::{HlodTree, PlaySession, WorldCellStore, WorldHlodBundle, WorldHlodCrossBundle};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
};

/// A proxy is valid only for this resident scene and local coordinate frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HlodKey {
    pub generation: u64,
    pub origin: [f64; 3],
    pub distant: Option<DistantKey>,
}

/// Quantized world-space camera region and persistent override revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DistantKey {
    pub region: CellCoord,
    pub height: i32,
    pub changes_generation: u64,
}

pub(crate) struct DistantPlan {
    pub store: WorldCellStore,
    pub cells: Vec<CellCoord>,
    pub camera: [f32; 3],
}

pub(crate) const DISTANT_MAX_CELLS: usize = 32;
pub(crate) const DISTANT_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const DISTANT_RANGE: f64 = 1500.;

pub(crate) struct Snapshot {
    pub key: HlodKey,
    pub origin: WorldOrigin,
    pub scene: Scene,
    pub cells: Vec<(CellCoord, Scene)>,
    pub distant: Option<DistantPlan>,
}

/// Render-only scene and selection tree, ready for use on the presentation thread.
pub struct PreparedHlod {
    pub key: HlodKey,
    pub scene: Scene,
    pub tree: HlodTree,
    pub distant_objects: Vec<SceneObject>,
    pub distant_errors: Vec<(CellCoord, String)>,
}

fn prepare(
    snapshot: Snapshot,
    bundle: &mut WorldHlodBundle,
    cross: &mut Option<WorldHlodCrossBundle>,
    current: impl Fn() -> bool,
) -> Result<Option<PreparedHlod>, String> {
    let Snapshot {
        key,
        origin,
        mut scene,
        cells,
        distant,
    } = snapshot;
    let mut groups = Vec::new();
    for (cell, source) in cells {
        if !current() {
            return Ok(None);
        }
        if let Some(cell_groups) = bundle.load_cell_groups(cell, &source, origin)? {
            for (asset, group) in cell_groups {
                scene.add_asset(asset)?;
                groups.push(group);
            }
        }
    }
    if !current() {
        return Ok(None);
    }
    let tree = HlodTree::new(&scene, &groups)?;
    let mut distant_objects = Vec::new();
    let mut distant_errors = Vec::new();
    if let Some(plan) = distant {
        let mut used_ids: BTreeSet<_> = scene.objects.iter().map(|o| o.id).collect();
        let mut counted_meshes = BTreeSet::new();
        let mut bytes = 0u64;
        let mut next_id = u64::MAX;
        let mut attempts = 0;
        let mut roots = Vec::new();
        let mut root_meshes = BTreeSet::new();
        let mut root_bytes = 0u64;
        for cell in plan.cells {
            if !current() {
                return Ok(None);
            }
            if !bundle.contains_cell(cell) {
                continue;
            }
            if attempts >= DISTANT_MAX_CELLS {
                break;
            }
            attempts += 1;
            let loaded = plan
                .store
                .load(cell)
                .and_then(|source| bundle.load_cell(cell, &source, origin));
            let (asset, group) = match loaded {
                Ok(Some(pair)) => pair,
                Ok(None) => continue,
                Err(error) => {
                    distant_errors.push((cell, error));
                    continue;
                }
            };
            if !current() {
                return Ok(None);
            }
            if !root_meshes.contains(&asset.id) {
                let mut estimate = Scene::default();
                estimate.add_asset(asset.clone())?;
                let size = estimate.estimated_heap_bytes();
                if size > DISTANT_MAX_BYTES.saturating_sub(root_bytes) {
                    continue;
                }
                root_bytes += size;
                root_meshes.insert(asset.id);
            }
            roots.push((cell, asset, group.transform));
        }
        let verified: BTreeMap<_, _> = roots
            .iter()
            .map(|(cell, asset, transform)| (*cell, (asset.id, transform.clone())))
            .collect();
        let mut cross_roots = Vec::new();
        if let Some(cross) = cross {
            let selection = cross.select(&verified, origin, plan.camera)?;
            cross_roots = selection.proxies;
            distant_errors.extend(selection.errors);
        }
        let mut covered = BTreeSet::new();
        let mut add = |asset: gana_core::MeshAsset,
                       transform: gana_core::Transform,
                       name: String|
         -> Result<bool, String> {
            if !counted_meshes.contains(&asset.id) {
                let mut estimate = Scene::default();
                estimate.add_asset(asset.clone())?;
                let size = estimate.estimated_heap_bytes();
                if size > DISTANT_MAX_BYTES.saturating_sub(bytes) {
                    return Ok(false);
                }
                bytes += size;
                counted_meshes.insert(asset.id);
            }
            let mesh = scene.add_asset(asset)?;
            while next_id != 0 && used_ids.contains(&next_id) {
                next_id -= 1;
            }
            if next_id == 0 {
                return Err("No render IDs available for distant HLOD".into());
            }
            used_ids.insert(next_id);
            distant_objects.push(SceneObject {
                id: next_id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name,
                transform,
            });
            next_id -= 1;
            Ok(true)
        };
        for root in cross_roots {
            let key = root.cells[0];
            if add(
                root.asset,
                root.transform,
                format!("Distant region {} {}", key.x, key.z),
            )? {
                covered.extend(root.cells);
            }
        }
        for (cell, asset, transform) in roots {
            if !covered.contains(&cell) {
                add(
                    asset,
                    transform,
                    format!("Distant cell {} {}", cell.x, cell.z),
                )?;
            }
        }
    }
    if !current() {
        return Ok(None);
    }
    Ok(Some(PreparedHlod {
        key,
        scene,
        tree,
        distant_objects,
        distant_errors,
    }))
}

#[derive(Default)]
struct Queue {
    pending: Option<(u64, Snapshot)>,
    result: Option<Result<PreparedHlod, String>>,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    revision: AtomicU64,
}

/// Keeps at most one pending request and one result. Older work is discarded
/// between cells and can never replace a newer request's result.
pub struct StreamedHlodWorker {
    shared: Arc<Shared>,
}

impl StreamedHlodWorker {
    pub fn open(root: &Path) -> Result<Self, String> {
        let mut bundle = WorldHlodBundle::open(root)?;
        let mut cross = WorldHlodCrossBundle::open_optional(root).unwrap_or_else(|error| {
            eprintln!("Cross-cell HLOD unavailable, using cell proxies: {error}");
            None
        });
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("gana-hlod".into())
            .spawn(move || loop {
                let Ok(mut queue) = worker.queue.lock() else {
                    return;
                };
                while queue.pending.is_none() && !queue.stopped {
                    let Ok(next) = worker.wake.wait(queue) else {
                        return;
                    };
                    queue = next;
                }
                if queue.stopped {
                    return;
                }
                let Some((revision, snapshot)) = queue.pending.take() else {
                    continue;
                };
                drop(queue);
                let current = || worker.revision.load(Ordering::Acquire) == revision;
                let result = prepare(snapshot, &mut bundle, &mut cross, current);
                let Ok(mut queue) = worker.queue.lock() else {
                    return;
                };
                if !queue.stopped && current() {
                    match result {
                        Ok(Some(prepared)) => queue.result = Some(Ok(prepared)),
                        Ok(None) => (),
                        Err(error) => queue.result = Some(Err(error)),
                    }
                }
            })
            .map_err(|e| format!("Could not start HLOD worker: {e}"))?;
        Ok(Self { shared })
    }

    /// Replace pending work with a snapshot of the currently resident cells.
    pub fn request(&self, game: &StreamedGame, session: &PlaySession) -> Result<(), String> {
        let snapshot = game.hlod_snapshot(session);
        self.enqueue(snapshot)
    }

    /// Request bounded render-only scenery beyond resident gameplay cells.
    pub fn request_distant(
        &self,
        game: &StreamedGame,
        session: &PlaySession,
        camera: [f32; 3],
    ) -> Result<(), String> {
        self.enqueue(game.hlod_distant_snapshot(session, camera)?)
    }

    fn enqueue(&self, snapshot: Snapshot) -> Result<(), String> {
        let mut queue = self
            .shared
            .queue
            .lock()
            .map_err(|_| "HLOD worker lock poisoned")?;
        if queue.stopped {
            return Err("HLOD worker stopped".into());
        }
        let revision = self
            .shared
            .revision
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        queue.result = None;
        queue.pending = Some((revision, snapshot));
        self.shared.wake.notify_one();
        Ok(())
    }

    /// Retrieve a completed result without waiting for disk access.
    pub fn poll(&self) -> Result<Option<PreparedHlod>, String> {
        self.shared
            .queue
            .lock()
            .map_err(|_| "HLOD worker lock poisoned")?
            .result
            .take()
            .transpose()
    }

    /// Invalidate pending and active work, for example after loading a checkpoint.
    pub fn cancel(&self) -> Result<(), String> {
        let mut queue = self
            .shared
            .queue
            .lock()
            .map_err(|_| "HLOD worker lock poisoned")?;
        self.shared.revision.fetch_add(1, Ordering::AcqRel);
        queue.pending = None;
        queue.result = None;
        Ok(())
    }
}

impl Drop for StreamedHlodWorker {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.stopped = true;
            queue.pending = None;
            queue.result = None;
            self.shared.revision.fetch_add(1, Ordering::AcqRel);
            self.shared.wake.notify_one();
        }
    }
}
