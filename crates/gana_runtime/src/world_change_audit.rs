use crate::{WorldBundle, WorldChangeIssue, WorldChanges};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc,
};
use std::thread::{self, JoinHandle};

/// Background, cancellable inspection of persistent world changes.
pub struct WorldChangeAudit {
    cancelled: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    result: Option<mpsc::Receiver<Result<Vec<WorldChangeIssue>, String>>>,
    worker: Option<JoinHandle<()>>,
}

impl WorldChangeAudit {
    pub fn start(bundle: &WorldBundle, changes: &WorldChanges) -> Result<Self, String> {
        let cells: Vec<_> = changes.changed_cells().collect();
        let total = cells.len();
        let store = bundle.store.clone();
        let catalog = bundle.catalog.clone();
        let changes = changes.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let stop = Arc::clone(&cancelled);
        let progress = Arc::clone(&completed);
        let (sender, result) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("gana-world-change-audit".into())
            .spawn(move || {
                let mut issues = Vec::new();
                for cell in cells {
                    if stop.load(Ordering::Acquire) {
                        let _ = sender.send(Err("World change audit cancelled".into()));
                        return;
                    }
                    let result = changes.audit_cell(&store, &catalog, cell);
                    if let Err(error) = result {
                        issues.push(WorldChangeIssue { cell, error });
                    }
                    progress.fetch_add(1, Ordering::Release);
                }
                let _ = sender.send(Ok(issues));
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

    /// Cancellation is cooperative between cell reads.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Returns the result once. Polling never waits for file IO.
    pub fn poll(&mut self) -> Option<Result<Vec<WorldChangeIssue>, String>> {
        let receiver = self.result.as_ref()?;
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("World change audit stopped unexpectedly".into())
            }
        };
        self.result = None;
        Some(result)
    }

    /// Wait for the current cell read and join the worker.
    pub fn join(mut self) -> Result<(), String> {
        self.cancel();
        self.worker.take().map_or(Ok(()), |worker| {
            worker
                .join()
                .map_err(|_| "World change audit stopped unexpectedly".into())
        })
    }
}

impl Drop for WorldChangeAudit {
    fn drop(&mut self) {
        self.cancel();
    }
}
