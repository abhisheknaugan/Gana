//! Debounced metadata polling for registered project files.
use crate::{AssetId, AssetRegistry};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stamp {
    Present(u64, SystemTime),
    Missing,
    Unavailable,
}

fn stamp(root: &Path, relative: &str) -> Stamp {
    let path = match root.join(relative).canonicalize() {
        Ok(path) if path.starts_with(root) => path,
        Ok(_) => return Stamp::Unavailable,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stamp::Missing,
        Err(_) => return Stamp::Unavailable,
    };
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => match meta.modified() {
            Ok(time) => Stamp::Present(meta.len(), time),
            Err(_) => Stamp::Unavailable,
        },
        _ => Stamp::Unavailable,
    }
}

struct Debouncer {
    baseline: BTreeMap<AssetId, Stamp>,
    candidates: BTreeMap<AssetId, Stamp>,
}

impl Debouncer {
    fn new(baseline: BTreeMap<AssetId, Stamp>) -> Self {
        Self {
            baseline,
            candidates: BTreeMap::new(),
        }
    }

    fn update(&mut self, observed: BTreeMap<AssetId, Stamp>) -> BTreeSet<AssetId> {
        let mut changes = BTreeSet::new();
        for (id, current) in observed {
            let Some(previous) = self.baseline.get_mut(&id) else {
                continue;
            };
            if *previous == current {
                self.candidates.remove(&id);
            } else if self.candidates.get(&id) == Some(&current) {
                *previous = current;
                self.candidates.remove(&id);
                changes.insert(id);
            } else {
                self.candidates.insert(id, current);
            }
        }
        changes
    }
}

/// Watches the files present in the supplied registry snapshot.
/// Changes are coalesced by ID until drained. New registrations require a new watch.
pub struct AssetWatch {
    cancel: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    changes: Arc<Mutex<BTreeSet<AssetId>>>,
    worker: Option<JoinHandle<()>>,
}

impl AssetWatch {
    pub fn start(
        root: &Path,
        registry: &AssetRegistry,
        interval: Duration,
    ) -> Result<Self, String> {
        let root: PathBuf = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() || registry.assets().is_empty() {
            return Err("A project folder and indexed assets are required".into());
        }
        let paths: Vec<_> = registry
            .assets()
            .iter()
            .map(|(&id, asset)| (id, asset.source().to_owned()))
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let changes = Arc::new(Mutex::new(BTreeSet::new()));
        let stop = Arc::clone(&cancel);
        let started = Arc::clone(&ready);
        let pending = Arc::clone(&changes);
        let interval = interval.clamp(Duration::from_millis(50), Duration::from_secs(60));
        let worker = thread::Builder::new()
            .name("gana-asset-watch".into())
            .spawn(move || {
                let scan = || -> Option<BTreeMap<AssetId, Stamp>> {
                    let mut observed = BTreeMap::new();
                    for (id, path) in &paths {
                        if stop.load(Ordering::Acquire) {
                            return None;
                        }
                        observed.insert(*id, stamp(&root, path));
                    }
                    Some(observed)
                };
                let Some(initial) = scan() else {
                    return;
                };
                let mut debounce = Debouncer::new(initial);
                started.store(true, Ordering::Release);
                loop {
                    thread::park_timeout(interval);
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Some(observed) = scan() else {
                        break;
                    };
                    let found = debounce.update(observed);
                    if !found.is_empty() {
                        pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .extend(found);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            ready,
            changes,
            worker: Some(worker),
        })
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }

    pub fn drain(&self) -> BTreeSet<AssetId> {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for AssetWatch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_ignores_transient_changes_and_tracks_deletion() {
        let mut registry = AssetRegistry::default();
        let id = registry.register("a").unwrap();
        let original = Stamp::Present(1, SystemTime::UNIX_EPOCH);
        let changed = Stamp::Present(2, SystemTime::UNIX_EPOCH);
        let sample = |stamp| BTreeMap::from([(id, stamp)]);
        let mut debounce = Debouncer::new(sample(original.clone()));
        assert!(debounce.update(sample(changed.clone())).is_empty());
        assert!(debounce.update(sample(original)).is_empty());
        assert!(debounce.update(sample(changed.clone())).is_empty());
        assert_eq!(debounce.update(sample(changed)), BTreeSet::from([id]));
        assert!(debounce.update(sample(Stamp::Missing)).is_empty());
        assert_eq!(
            debounce.update(sample(Stamp::Missing)),
            BTreeSet::from([id])
        );
    }

    #[test]
    fn watcher_reports_missing_file_creation_and_removal() {
        let root = std::env::temp_dir().join(format!("gana-watch-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut registry = AssetRegistry::default();
        let id = registry.register("source.bin").unwrap();
        let watch = AssetWatch::start(&root, &registry, Duration::from_millis(50)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !watch.ready() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(root.join("source.bin"), b"data").unwrap();
        loop {
            let changes = watch.drain();
            if changes.contains(&id) {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(root.join("source.bin")).unwrap();
        loop {
            let changes = watch.drain();
            if changes.contains(&id) {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        drop(watch);
        std::fs::remove_dir_all(root).unwrap();
    }
}
