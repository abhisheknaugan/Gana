use crate::{WorldBundle, WorldChangeLayers, WorldLayerEdit};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc,
};
use std::thread::{self, JoinHandle};

/// A resolved layer stack tied to the exact original stack.
pub struct PreparedWorldLayers {
    pub(crate) original: WorldChangeLayers,
    pub(crate) candidate: WorldChangeLayers,
}

impl PreparedWorldLayers {
    pub fn layers(&self) -> &WorldChangeLayers {
        &self.candidate
    }
}

/// Resolves a batch of layer edits off the calling thread.
/// Cancellation is checked between layers and after base validation.
pub struct WorldLayerValidation {
    cancelled: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    result: Option<mpsc::Receiver<Result<PreparedWorldLayers, String>>>,
    worker: Option<JoinHandle<()>>,
}

impl WorldLayerValidation {
    pub fn start(
        bundle: &WorldBundle,
        layers: &WorldChangeLayers,
        edits: Vec<WorldLayerEdit>,
    ) -> Result<Self, String> {
        Self::start_in(&bundle.store, &bundle.catalog, layers, edits)
    }

    pub(crate) fn start_in(
        store: &crate::WorldCellStore,
        catalog: &gana_core::WorldCellCatalog,
        layers: &WorldChangeLayers,
        edits: Vec<WorldLayerEdit>,
    ) -> Result<Self, String> {
        if edits.len() > 1024 {
            return Err("Too many world layer edits".into());
        }
        let store = store.clone();
        let catalog = catalog.clone();
        let original = layers.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(0));
        let stop = Arc::clone(&cancelled);
        let done = Arc::clone(&completed);
        let size = Arc::clone(&total);
        let (sender, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("gana-world-layer-validation".into())
            .spawn(move || {
                let result = (|| {
                    let mut candidate = original.clone();
                    candidate.apply_edits_in(&edits, &store, &catalog, |count, all| {
                        if stop.load(Ordering::Acquire) {
                            return Err("World layer validation cancelled".into());
                        }
                        size.store(all, Ordering::Release);
                        done.store(count, Ordering::Release);
                        Ok(())
                    })?;
                    if stop.load(Ordering::Acquire) {
                        return Err("World layer validation cancelled".into());
                    }
                    Ok(PreparedWorldLayers {
                        original,
                        candidate,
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
        (
            self.completed.load(Ordering::Acquire),
            self.total.load(Ordering::Acquire),
        )
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn poll(&mut self) -> Option<Result<PreparedWorldLayers, String>> {
        let receiver = self.result.as_ref()?;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("World layer validation stopped unexpectedly".into())
            }
        };
        self.result = None;
        Some(result)
    }

    /// Cancel and wait for the current validation operation.
    pub fn join(mut self) -> Result<(), String> {
        self.cancel();
        self.worker.take().map_or(Ok(()), |worker| {
            worker
                .join()
                .map_err(|_| "World layer validation stopped unexpectedly".into())
        })
    }
}

impl Drop for WorldLayerValidation {
    fn drop(&mut self) {
        self.cancel();
    }
}
