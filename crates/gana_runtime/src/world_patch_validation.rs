use crate::{WorldBundle, WorldChangePatch, WorldChanges};
use gana_core::CellCoord;
use std::collections::BTreeSet;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc,
};
use std::thread::{self, JoinHandle};

/// A validated candidate tied to the exact override snapshot used for preparation.
pub struct PreparedWorldPatch {
    pub(crate) base: WorldChanges,
    pub(crate) candidate: WorldChanges,
    pub(crate) cells: BTreeSet<CellCoord>,
}

impl PreparedWorldPatch {
    pub fn changes(&self) -> &WorldChanges {
        &self.candidate
    }
}

/// Background validation of a patch against a snapshot of world overrides.
/// The result is a candidate snapshot. Check the current state before installing it.
pub struct WorldPatchValidation {
    cancelled: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    result: Option<mpsc::Receiver<Result<PreparedWorldPatch, String>>>,
    worker: Option<JoinHandle<()>>,
}

impl WorldPatchValidation {
    pub fn start(
        bundle: &WorldBundle,
        changes: &WorldChanges,
        patch: &WorldChangePatch,
    ) -> Result<Self, String> {
        let store = bundle.store.clone();
        let catalog = bundle.catalog.clone();
        let changes = changes.clone();
        let patch = patch.clone();
        let cells = patch.affected_cells();
        let total = cells.len();
        let cancelled = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let stop = Arc::clone(&cancelled);
        let progress = Arc::clone(&completed);
        let (sender, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("gana-world-patch-validation".into())
            .spawn(move || {
                let result = (|| {
                    let check_cancelled = || {
                        if stop.load(Ordering::Acquire) {
                            Err("World patch validation cancelled".to_string())
                        } else {
                            Ok(())
                        }
                    };
                    check_cancelled()?;
                    let next = changes.stage_patch(&patch)?;
                    for &cell in &cells {
                        check_cancelled()?;
                        next.audit_cell(&store, &catalog, cell)?;
                        progress.fetch_add(1, Ordering::Release);
                    }
                    check_cancelled()?;
                    Ok(PreparedWorldPatch {
                        base: changes,
                        candidate: next,
                        cells,
                    })
                })();
                let _ = sender.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancelled,
            completed,
            total,
            result: Some(result),
            worker: Some(worker),
        })
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.completed.load(Ordering::Acquire), self.total)
    }

    /// Cancellation is checked between cell reads.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn poll(&mut self) -> Option<Result<PreparedWorldPatch, String>> {
        let receiver = self.result.as_ref()?;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("World patch validation stopped unexpectedly".into())
            }
        };
        self.result = None;
        Some(result)
    }

    /// Cancel and wait for the current cell read to finish.
    pub fn join(mut self) -> Result<(), String> {
        self.cancel();
        self.worker.take().map_or(Ok(()), |worker| {
            worker
                .join()
                .map_err(|_| "World patch validation stopped unexpectedly".into())
        })
    }
}

impl Drop for WorldPatchValidation {
    fn drop(&mut self) {
        self.cancel();
    }
}
