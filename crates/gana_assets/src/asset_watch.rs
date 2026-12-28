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
    Content(u64, [u8; 32]),
    Missing,
    Unavailable(WatchIssue),
}

/// A registered file that cannot currently be inspected by the watcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchIssue {
    OutsideProject,
    NotAFile,
    TooLarge { bytes: u64, limit: usize },
    Io(String),
}

/// One atomic drain of direct file changes and their transitive dependents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchChanges {
    pub changed: BTreeSet<AssetId>,
    pub affected: BTreeSet<AssetId>,
}

/// Metadata polling is the default. Content polling also reads bounded files
/// and detects edits that preserve size and modification time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AssetWatchMode {
    #[default]
    Metadata,
    Content {
        max_file_bytes: usize,
    },
}

fn stamp(root: &Path, relative: &str, mode: AssetWatchMode) -> Stamp {
    let path = match root.join(relative).canonicalize() {
        Ok(path) if path.starts_with(root) => path,
        Ok(_) => return Stamp::Unavailable(WatchIssue::OutsideProject),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stamp::Missing,
        Err(e) => return Stamp::Unavailable(WatchIssue::Io(e.to_string())),
    };
    if let AssetWatchMode::Content { max_file_bytes } = mode {
        match std::fs::metadata(&path) {
            Ok(meta) if !meta.is_file() => return Stamp::Unavailable(WatchIssue::NotAFile),
            Ok(meta) if meta.len() > max_file_bytes as u64 => {
                return Stamp::Unavailable(WatchIssue::TooLarge {
                    bytes: meta.len(),
                    limit: max_file_bytes,
                });
            }
            Ok(_) => {}
            Err(e) => return Stamp::Unavailable(WatchIssue::Io(e.to_string())),
        }
        return match super::read_file(&path, max_file_bytes) {
            Ok(bytes) => Stamp::Content(bytes.len() as u64, super::digest::digest(&bytes)),
            Err(e) => Stamp::Unavailable(WatchIssue::Io(e)),
        };
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => match meta.modified() {
            Ok(time) => Stamp::Present(meta.len(), time),
            Err(e) => Stamp::Unavailable(WatchIssue::Io(e.to_string())),
        },
        Ok(_) => Stamp::Unavailable(WatchIssue::NotAFile),
        Err(e) => Stamp::Unavailable(WatchIssue::Io(e.to_string())),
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

    fn observe(&mut self, id: AssetId, current: Stamp) -> bool {
        let Some(previous) = self.baseline.get_mut(&id) else {
            return false;
        };
        if *previous == current {
            self.candidates.remove(&id);
        } else if self.candidates.get(&id) == Some(&current) {
            *previous = current;
            self.candidates.remove(&id);
            return true;
        } else {
            self.candidates.insert(id, current);
        }
        false
    }
}

/// Watches the files present in the supplied registry snapshot.
/// Changes are coalesced by ID until drained. New registrations require a new watch.
pub struct AssetWatch {
    cancel: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    changes: Arc<Mutex<BTreeSet<AssetId>>>,
    issues: Arc<Mutex<BTreeMap<AssetId, WatchIssue>>>,
    worker: Option<JoinHandle<()>>,
}

enum WatchSources {
    Paths(Vec<(AssetId, String)>),
    Registry(Arc<AssetRegistry>),
}

impl WatchSources {
    fn is_empty(&self) -> bool {
        match self {
            Self::Paths(paths) => paths.is_empty(),
            Self::Registry(registry) => registry.assets().is_empty(),
        }
    }

    fn visit(&self, mut visit: impl FnMut(AssetId, &str) -> bool) -> bool {
        match self {
            Self::Paths(paths) => paths.iter().all(|(id, path)| visit(*id, path)),
            Self::Registry(registry) => registry
                .assets()
                .iter()
                .all(|(&id, asset)| visit(id, asset.source())),
        }
    }
}

impl AssetWatch {
    pub fn start(
        root: &Path,
        registry: &AssetRegistry,
        interval: Duration,
    ) -> Result<Self, String> {
        Self::start_with_mode(root, registry, interval, AssetWatchMode::Metadata)
    }

    /// Content mode reads each registered file on every poll. Files over the
    /// limit are reported as unavailable, and can be watched with a larger limit.
    pub fn start_with_mode(
        root: &Path,
        registry: &AssetRegistry,
        interval: Duration,
        mode: AssetWatchMode,
    ) -> Result<Self, String> {
        let paths = registry
            .assets()
            .iter()
            .map(|(&id, asset)| (id, asset.source().to_owned()))
            .collect();
        Self::start_sources(root, WatchSources::Paths(paths), interval, mode)
    }

    /// Watch a shared immutable registry without copying all source paths.
    pub fn start_shared(
        root: &Path,
        registry: Arc<AssetRegistry>,
        interval: Duration,
    ) -> Result<Self, String> {
        Self::start_sources(
            root,
            WatchSources::Registry(registry),
            interval,
            AssetWatchMode::Metadata,
        )
    }

    fn start_sources(
        root: &Path,
        sources: WatchSources,
        interval: Duration,
        mode: AssetWatchMode,
    ) -> Result<Self, String> {
        if matches!(mode, AssetWatchMode::Content { max_file_bytes } if !(1..=super::MAX_FILE).contains(&max_file_bytes))
        {
            return Err("Content watch limit must be between 1 byte and 64 MiB".into());
        }
        let root: PathBuf = root.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() || sources.is_empty() {
            return Err("A project folder and indexed assets are required".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let changes = Arc::new(Mutex::new(BTreeSet::new()));
        let issues = Arc::new(Mutex::new(BTreeMap::new()));
        let stop = Arc::clone(&cancel);
        let started = Arc::clone(&ready);
        let pending = Arc::clone(&changes);
        let diagnostics = Arc::clone(&issues);
        let interval = interval.clamp(Duration::from_millis(50), Duration::from_secs(60));
        let worker = thread::Builder::new()
            .name("gana-asset-watch".into())
            .spawn(move || {
                let mut initial = BTreeMap::new();
                let mut initial_issues = BTreeMap::new();
                if !sources.visit(|id, path| {
                    if stop.load(Ordering::Acquire) {
                        return false;
                    }
                    let current = stamp(&root, path, mode);
                    if let Stamp::Unavailable(issue) = &current {
                        initial_issues.insert(id, issue.clone());
                    }
                    initial.insert(id, current);
                    true
                }) {
                    return;
                }
                *diagnostics.lock().unwrap_or_else(|e| e.into_inner()) = initial_issues;
                let mut debounce = Debouncer::new(initial);
                started.store(true, Ordering::Release);
                loop {
                    thread::park_timeout(interval);
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let mut found = BTreeSet::new();
                    let mut scan_issues = BTreeMap::new();
                    // The source list is immutable for this watch. Update its
                    // baseline in place instead of building another full map.
                    if !sources.visit(|id, path| {
                        if stop.load(Ordering::Acquire) {
                            return false;
                        }
                        let current = stamp(&root, path, mode);
                        if let Stamp::Unavailable(issue) = &current {
                            scan_issues.insert(id, issue.clone());
                        }
                        if debounce.observe(id, current) {
                            found.insert(id);
                        }
                        true
                    }) {
                        break;
                    }
                    *diagnostics.lock().unwrap_or_else(|e| e.into_inner()) = scan_issues;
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
            issues,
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

    /// Wake the worker for an early scan. Changes still require two matching
    /// observations. Repeated requests may coalesce.
    pub fn request_scan(&self) -> bool {
        if let Some(worker) = &self.worker {
            if !worker.is_finished() {
                worker.thread().unpark();
                return true;
            }
        }
        false
    }

    /// Latest scan's unavailable files. Missing files are reported as changes.
    pub fn issues(&self) -> BTreeMap<AssetId, WatchIssue> {
        self.issues
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn drain(&self) -> BTreeSet<AssetId> {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Drain changes and their transitive dependents using the supplied registry.
    /// If any ID is missing from the registry, pending changes remain for retry.
    pub fn drain_affected(&self, registry: &AssetRegistry) -> Result<BTreeSet<AssetId>, String> {
        Ok(self.drain_report(registry)?.affected)
    }

    /// Preserve direct changes separately from dependents. If resolution fails,
    /// the entire pending set remains available for a later retry.
    pub fn drain_report(&self, registry: &AssetRegistry) -> Result<WatchChanges, String> {
        let mut changes = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let affected = registry.affected_by_many(changes.iter().copied())?;
        let changed = std::mem::take(&mut *changes);
        Ok(WatchChanges { changed, affected })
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
    #[ignore = "synthetic release benchmark"]
    fn streaming_debounce_benchmark() {
        const COUNT: u64 = 250_000;
        const SCANS: usize = 10;
        let id = |n| AssetId::from_value(n).unwrap();
        let initial: BTreeMap<_, _> = (1..=COUNT)
            .map(|n| (id(n), Stamp::Present(1, SystemTime::UNIX_EPOCH)))
            .collect();
        let stamp = |n| Stamp::Present(if n <= 10 { 2 } else { 1 }, SystemTime::UNIX_EPOCH);
        let mut old = Debouncer::new(initial.clone());
        let started = std::time::Instant::now();
        let mut expected = BTreeSet::new();
        for _ in 0..SCANS {
            let observed: BTreeMap<_, _> = (1..=COUNT).map(|n| (id(n), stamp(n))).collect();
            for (id, current) in observed {
                if old.observe(id, current) {
                    expected.insert(id);
                }
            }
        }
        let rebuilt = started.elapsed();
        let mut streaming = Debouncer::new(initial);
        let started = std::time::Instant::now();
        let mut actual = BTreeSet::new();
        for _ in 0..SCANS {
            for n in 1..=COUNT {
                if streaming.observe(id(n), stamp(n)) {
                    actual.insert(id(n));
                }
            }
        }
        let streamed = started.elapsed();
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), 10);
        assert_eq!(streaming.baseline, old.baseline);
        eprintln!("{COUNT} stamps, {SCANS} scans: rebuilt {rebuilt:?}, streamed {streamed:?} (filesystem excluded)");
    }

    #[test]
    fn shared_watch_keeps_its_original_registry_snapshot() {
        let root = std::env::temp_dir().join(format!("gana-shared-watch-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("source"), b"one").unwrap();
        let mut registry = AssetRegistry::default();
        let id = registry.register("source").unwrap();
        let mut registry = Arc::new(registry);
        let watch = AssetWatch::start_shared(&root, Arc::clone(&registry), Duration::from_secs(60))
            .unwrap();
        assert_eq!(Arc::strong_count(&registry), 2);
        Arc::make_mut(&mut registry).register("new-source").unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !watch.ready() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(root.join("source"), b"longer").unwrap();
        loop {
            assert!(watch.request_scan());
            thread::sleep(Duration::from_millis(20));
            if watch.drain().contains(&id) {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
        }
        drop(watch);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn content_stamps_detect_equal_length_edits_and_bound_reads() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-content-watch-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let mode = AssetWatchMode::Content { max_file_bytes: 4 };
        assert_eq!(stamp(&root, "file", mode), Stamp::Missing);
        std::fs::write(root.join("file"), b"abcd").unwrap();
        let first = stamp(&root, "file", mode);
        std::fs::write(root.join("file"), b"efgh").unwrap();
        assert_ne!(first, stamp(&root, "file", mode));
        std::fs::write(root.join("file"), b"abcde").unwrap();
        assert_eq!(
            stamp(&root, "file", mode),
            Stamp::Unavailable(WatchIssue::TooLarge { bytes: 5, limit: 4 })
        );
        let mut registry = AssetRegistry::default();
        registry.register("file").unwrap();
        assert!(AssetWatch::start_with_mode(
            &root,
            &registry,
            Duration::from_secs(1),
            AssetWatchMode::Content { max_file_bytes: 0 }
        )
        .is_err());
        std::fs::remove_file(root.join("file")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn debounce_ignores_transient_changes_and_tracks_deletion() {
        let mut registry = AssetRegistry::default();
        let id = registry.register("a").unwrap();
        let original = Stamp::Present(1, SystemTime::UNIX_EPOCH);
        let changed = Stamp::Present(2, SystemTime::UNIX_EPOCH);
        let mut debounce = Debouncer::new(BTreeMap::from([(id, original.clone())]));
        assert!(!debounce.observe(id, changed.clone()));
        assert!(!debounce.observe(id, original));
        assert!(!debounce.observe(id, changed.clone()));
        assert!(debounce.observe(id, changed));
        assert!(!debounce.observe(id, Stamp::Missing));
        assert!(debounce.observe(id, Stamp::Missing));
        assert!(!debounce.observe(AssetId::from_value(id.value() + 1).unwrap(), Stamp::Missing));
    }

    #[test]
    fn draining_affected_preserves_changes_on_registry_mismatch() {
        let mut registry = AssetRegistry::default();
        let texture = registry.register("texture.png").unwrap();
        let model = registry.register("model.gltf").unwrap();
        registry.set_dependencies(model, &[texture]).unwrap();
        let watch = AssetWatch {
            cancel: Arc::new(AtomicBool::new(false)),
            ready: Arc::new(AtomicBool::new(true)),
            changes: Arc::new(Mutex::new(BTreeSet::from([texture]))),
            issues: Arc::new(Mutex::new(BTreeMap::new())),
            worker: None,
        };
        assert!(watch.drain_affected(&AssetRegistry::default()).is_err());
        let report = watch.drain_report(&registry).unwrap();
        assert_eq!(report.changed, BTreeSet::from([texture]));
        assert_eq!(report.affected, BTreeSet::from([texture, model]));
        assert!(watch.drain_affected(&registry).unwrap().is_empty());
        assert!(watch.drain().is_empty());
    }

    #[test]
    fn requested_scans_detect_changes_without_waiting_for_interval() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-watch-rescan-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("source"), b"one").unwrap();
        let mut registry = AssetRegistry::default();
        let id = registry.register("source").unwrap();
        let watch = AssetWatch::start_with_mode(
            &root,
            &registry,
            Duration::from_secs(60),
            AssetWatchMode::Content { max_file_bytes: 16 },
        )
        .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !watch.ready() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(root.join("source"), b"two").unwrap();
        loop {
            assert!(watch.request_scan());
            thread::sleep(Duration::from_millis(20));
            if watch.drain().contains(&id) {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
        }
        drop(watch);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn content_watch_reports_and_recovers_from_oversized_files() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-watch-issues-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("model"), b"12345").unwrap();
        let mut registry = AssetRegistry::default();
        let id = registry.register("model").unwrap();
        let watch = AssetWatch::start_with_mode(
            &root,
            &registry,
            Duration::from_millis(50),
            AssetWatchMode::Content { max_file_bytes: 4 },
        )
        .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !watch.ready() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            watch.issues().get(&id),
            Some(&WatchIssue::TooLarge { bytes: 5, limit: 4 })
        );
        std::fs::write(root.join("model"), b"1234").unwrap();
        loop {
            if watch.drain().contains(&id) && watch.issues().is_empty() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        drop(watch);
        std::fs::remove_dir_all(root).unwrap();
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
