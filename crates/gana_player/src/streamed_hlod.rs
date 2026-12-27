//! Background preparation of render-only streamed HLOD proxies.
use crate::world::StreamedGame;
use gana_core::{CellCoord, Scene, WorldOrigin};
use gana_runtime::{HlodTree, PlaySession, WorldHlodBundle};
use std::{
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
}

pub(crate) struct Snapshot {
    pub key: HlodKey,
    pub origin: WorldOrigin,
    pub scene: Scene,
    pub cells: Vec<(CellCoord, Scene)>,
}

/// Render-only scene and selection tree, ready for use on the presentation thread.
pub struct PreparedHlod {
    pub key: HlodKey,
    pub scene: Scene,
    pub tree: HlodTree,
}

fn prepare(
    snapshot: Snapshot,
    bundle: &mut WorldHlodBundle,
    current: impl Fn() -> bool,
) -> Result<Option<PreparedHlod>, String> {
    let Snapshot {
        key,
        origin,
        mut scene,
        cells,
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
    Ok(Some(PreparedHlod { key, scene, tree }))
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
                let result = prepare(snapshot, &mut bundle, current);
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
