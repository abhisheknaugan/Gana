//! Explicit editor operations for the project asset registry.
use gana_assets::{AssetId, AssetRegistry, AssetWatch, ProjectCatalog, RegistryInspection};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshExpectation {
    Mesh(u64),
    Fingerprint(String),
}

struct IndexJob {
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    reported: Option<usize>,
    result: Receiver<Result<IndexResult, String>>,
}

impl Drop for IndexJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct IndexResult {
    registry: Arc<AssetRegistry>,
    changed: bool,
    discard: bool,
    indexed: usize,
    failed: usize,
    unavailable: usize,
    errors: Vec<String>,
}

// Large snapshots can contain several maps per asset. Release their last
// reference off the interaction thread when publishing or discarding a job.
fn retire_registry(registry: Arc<AssetRegistry>) {
    if Arc::strong_count(&registry) == 1 && !registry.assets().is_empty() {
        let _ = std::thread::Builder::new()
            .name("gana-registry-release".into())
            .spawn(move || drop(registry));
    }
}

pub enum IndexUpdate {
    Unchanged,
    Running {
        completed: usize,
        total: usize,
    },
    Finished {
        indexed: usize,
        failed: usize,
        unavailable: usize,
        errors: Vec<String>,
    },
    Failed(String),
}

pub enum WatchUpdate {
    Unchanged,
    Ready,
    Changed(usize),
    Failed(String),
    Stopped,
}

#[derive(Default)]
pub struct ProjectRegistry {
    registry: Arc<AssetRegistry>,
    file: Option<PathBuf>,
    saved: Option<[u8; 32]>,
    focused: Option<String>,
    dirty: bool,
    job: Option<IndexJob>,
    watch: Option<AssetWatch>,
    watch_root: Option<PathBuf>,
    watch_ready: bool,
    watch_error: Option<String>,
    changes: BTreeSet<AssetId>,
    pending_changes: BTreeSet<AssetId>,
    pending_refresh: Option<(PathBuf, BTreeMap<String, RefreshExpectation>)>,
}

impl ProjectRegistry {
    pub fn save_dependency_index(&self, path: &Path) -> Result<(), String> {
        if self.indexing() {
            return Err("Wait for project indexing or cancel it first".into());
        }
        self.registry.save_dependency_index(path)
    }

    /// Resolve only changes observed since the last automatic reimport attempt.
    pub fn pending_affected_paths(&self) -> Result<Vec<String>, String> {
        let affected = self
            .registry
            .affected_by_many(self.pending_changes.iter().copied())?;
        Ok(affected
            .iter()
            .map(|id| self.registry.assets()[id].source().to_owned())
            .collect())
    }

    pub fn clear_pending_changes(&mut self) {
        self.pending_changes.clear();
    }

    pub fn has_pending_changes(&self) -> bool {
        !self.pending_changes.is_empty()
    }

    pub fn affected_paths(&self) -> Result<Vec<String>, String> {
        let affected = self
            .registry
            .affected_by_many(self.changes.iter().copied())?;
        Ok(affected
            .iter()
            .map(|id| self.registry.assets()[id].source().to_owned())
            .collect())
    }

    pub fn start_watch(&mut self, root: &Path) -> Result<(), String> {
        self.start_watch_with_interval(root, Duration::from_secs(3))
    }

    pub fn start_watch_with_interval(
        &mut self,
        root: &Path,
        interval: Duration,
    ) -> Result<(), String> {
        let watch = AssetWatch::start_shared(root, Arc::clone(&self.registry), interval)?;
        self.stop_watch();
        self.watch = Some(watch);
        self.watch_root = Some(root.to_owned());
        self.watch_ready = false;
        self.watch_error = None;
        Ok(())
    }

    pub fn stop_watch(&mut self) {
        if let Some(watch) = self.watch.take() {
            let observed = watch.drain();
            self.pending_changes.extend(observed.iter().copied());
            self.changes.extend(observed);
        }
        self.watch_root = None;
        self.watch_ready = false;
        self.watch_error = None;
    }

    fn refresh_watch(&mut self) {
        if let Some(root) = self.watch_root.clone() {
            self.stop_watch();
            if let Err(error) = self.start_watch(&root) {
                self.watch_error = Some(format!("Asset watch stopped: {error}"));
            }
        }
    }

    pub fn poll_watch(&mut self) -> WatchUpdate {
        if let Some(error) = self.watch_error.take() {
            return WatchUpdate::Failed(error);
        }
        let Some(watch) = self.watch.as_ref() else {
            return WatchUpdate::Stopped;
        };
        if !watch.running() {
            self.stop_watch();
            return WatchUpdate::Failed("Asset watcher stopped unexpectedly".into());
        }
        let observed = watch.drain();
        if !observed.is_empty() {
            self.pending_changes.extend(observed.iter().copied());
            self.changes.extend(observed);
            return WatchUpdate::Changed(self.changes.len());
        }
        if watch.ready() && !self.watch_ready {
            self.watch_ready = true;
            return WatchUpdate::Ready;
        }
        WatchUpdate::Unchanged
    }

    pub fn dismiss_changes(&mut self) {
        self.changes.clear();
        self.pending_changes.clear();
    }

    pub fn change_report(&self) -> Result<String, String> {
        if self.changes.is_empty() {
            return Ok("No indexed file changes reported".into());
        }
        let affected = self
            .registry
            .affected_by_many(self.changes.iter().copied())?;
        let mut report = format!("Changed files ({})", self.changes.len());
        for id in self.changes.iter().take(50) {
            if let Some(asset) = self.registry.assets().get(id) {
                report.push_str(&format!("\n{}", asset.source()));
            }
        }
        report.push_str(&format!("\n\nAffected assets ({})", affected.len()));
        for id in affected.iter().take(50) {
            report.push_str(&format!("\n{}", self.registry.assets()[id].source()));
        }
        if self.changes.len() > 50 || affected.len() > 50 {
            report.push_str("\nAdditional entries omitted.");
        }
        Ok(report)
    }
    fn relative_model(catalog: &ProjectCatalog, index: usize) -> Result<String, String> {
        let asset = catalog.assets.get(index).ok_or("Unknown project model")?;
        let mut parts = Vec::new();
        for part in asset.relative_path.components() {
            let Component::Normal(part) = part else {
                return Err("Invalid project model path".into());
            };
            parts.push(part.to_str().ok_or("Model path must be valid Unicode")?);
        }
        Ok(parts.join("/"))
    }

    pub fn indexing(&self) -> bool {
        self.job.is_some()
    }

    /// Build a staged index off the interaction thread. Cancellation discards all changes.
    pub fn start_index(&mut self, catalog: &ProjectCatalog) -> Result<(), String> {
        if self.indexing() {
            return Err("Project indexing is already running".into());
        }
        let paths = (0..catalog.assets.len())
            .map(|i| Self::relative_model(catalog, i))
            .map(|path| path.map(|path| (path, None)))
            .collect::<Result<Vec<_>, _>>()?;
        self.start_index_paths(catalog.root.clone(), paths)
    }

    pub fn start_focused_index(&mut self, root: &Path) -> Result<(), String> {
        let source = self.focused.clone().ok_or("Click a project model first")?;
        self.start_index_paths(root.to_owned(), vec![(source, None)])
    }

    /// Refresh existing indexed models after scene reimport. The worker checks
    /// that each source still produces the mesh applied to the scene.
    pub fn start_reimport_refresh(
        &mut self,
        root: &Path,
        sources: BTreeMap<String, RefreshExpectation>,
    ) -> Result<bool, String> {
        if sources.is_empty() {
            return Ok(false);
        }
        if self.indexing() {
            if let Some((pending_root, pending)) = self.pending_refresh.as_mut() {
                if pending_root != root {
                    return Err("A registry refresh is queued for another project".into());
                }
                pending.extend(sources);
            } else {
                self.pending_refresh = Some((root.to_owned(), sources));
            }
            return Ok(true);
        }
        if self.registry.assets().is_empty() {
            return Ok(false);
        }
        let paths = sources
            .into_iter()
            .map(|(path, expectation)| (path, Some(expectation)))
            .collect();
        self.start_index_paths(root.to_owned(), paths)?;
        Ok(true)
    }

    fn start_index_paths(
        &mut self,
        root: PathBuf,
        paths: Vec<(String, Option<RefreshExpectation>)>,
    ) -> Result<(), String> {
        if self.indexing() {
            return Err("Project indexing is already running".into());
        }
        if paths.is_empty() {
            return Err("No project models to index".into());
        }
        let total = paths.len();
        self.start_index_iter(total, root, move || {
            Ok(paths.into_iter().map(|path| Ok(Some(path))))
        })
    }

    /// Index source records in the worker without collecting all model paths.
    pub fn start_paged_index(
        &mut self,
        index: &Path,
        root: &Path,
        count: u64,
    ) -> Result<(), String> {
        let total = usize::try_from(count).map_err(|_| "Catalog is too large")?;
        if total == 0 {
            return Err("No project sources to index".into());
        }
        let index = index.to_owned();
        self.start_index_iter(total, root.to_owned(), move || {
            let mut catalog = gana_assets::PagedContentCatalog::open(&index)?;
            if catalog.len() != count {
                return Err("Catalog changed. Reopen it before indexing".into());
            }
            Ok((0..count).map(move |i| {
                let asset = catalog.asset(i)?.ok_or("Missing catalog record")?;
                if asset.kind != gana_assets::ContentKind::Model {
                    return Ok(None);
                }
                let path = asset
                    .relative_path
                    .to_str()
                    .ok_or("Model path must be valid Unicode")?
                    .replace('\\', "/");
                Ok(Some((path, None)))
            }))
        })
    }

    fn start_index_iter<F, I>(
        &mut self,
        total: usize,
        root: PathBuf,
        make_paths: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Result<I, String> + Send + 'static,
        I: Iterator<Item = Result<Option<(String, Option<RefreshExpectation>)>, String>>,
    {
        if self.indexing() {
            return Err("Project indexing is already running".into());
        }
        let mut registry = Arc::clone(&self.registry);
        let cancel = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let worker_cancel = Arc::clone(&cancel);
        let worker_completed = Arc::clone(&completed);
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-project-index".into())
            .spawn(move || {
                let paths = match make_paths() {
                    Ok(paths) => paths,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        return;
                    }
                };
                let mut indexed = 0;
                let mut failed = 0;
                let mut unavailable = 0;
                let mut errors = Vec::new();
                let mut changed = false;
                let mut discard = false;
                for entry in paths {
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    let (path, expected_mesh) = match entry {
                        Ok(Some(path)) => path,
                        Ok(None) => {
                            worker_completed.fetch_add(1, Ordering::Release);
                            continue;
                        }
                        Err(error) => {
                            let _ = sender.send(Err(error));
                            return;
                        }
                    };
                    let mut fingerprint = None;
                    let path = if let Some(expected) = expected_mesh {
                        let relative = Self::project_path(&root, &root.join(&path));
                        let verified = relative.and_then(|relative| {
                            if registry.find(&relative)?.is_none() {
                                return Ok(None);
                            }
                            let path = root.join(&relative);
                            let stamp = match expected {
                                RefreshExpectation::Mesh(mesh) => {
                                    let (asset, stamp) = gana_assets::import_model_snapshot(&path)?;
                                    if asset.id != mesh {
                                        return Err("Model changed since scene reimport".into());
                                    }
                                    stamp
                                }
                                RefreshExpectation::Fingerprint(stamp) => {
                                    if gana_assets::model_fingerprint(&path)? != stamp {
                                        return Err("Model changed since scene reimport".into());
                                    }
                                    stamp
                                }
                            };
                            Ok(Some((relative, stamp)))
                        });
                        match verified {
                            Ok(Some((relative, stamp))) => {
                                fingerprint = Some(stamp);
                                relative
                            }
                            Ok(None) => {
                                worker_completed.fetch_add(1, Ordering::Release);
                                continue;
                            }
                            Err(error) => {
                                failed += 1;
                                if errors.len() < 20 {
                                    errors.push(format!("{path}: {error}"));
                                }
                                worker_completed.fetch_add(1, Ordering::Release);
                                continue;
                            }
                        }
                    } else {
                        path
                    };
                    match Arc::make_mut(&mut registry).index_model_with_change(&root, &path) {
                        Ok((inspection, model_changed)) => {
                            if let Some(stamp) = fingerprint {
                                if gana_assets::model_fingerprint(&root.join(&path)).as_ref()
                                    != Ok(&stamp)
                                {
                                    discard = true;
                                    indexed = 0;
                                    unavailable = 0;
                                    failed += 1;
                                    errors.push(format!(
                                        "{path}: model changed during registry refresh; retry"
                                    ));
                                    worker_completed.fetch_add(1, Ordering::Release);
                                    break;
                                }
                            }
                            changed |= model_changed;
                            indexed += 1;
                            unavailable += inspection.unavailable.len();
                            for (path, error) in inspection.unavailable {
                                if errors.len() < 20 {
                                    errors.push(format!("Unavailable {path}: {error}"));
                                }
                            }
                        }
                        Err(error) => {
                            failed += 1;
                            if errors.len() < 20 {
                                errors.push(format!("{path}: {error}"));
                            }
                        }
                    }
                    worker_completed.fetch_add(1, Ordering::Release);
                }
                if !worker_cancel.load(Ordering::Acquire) {
                    let _ = sender.send(Ok(IndexResult {
                        registry,
                        changed,
                        discard,
                        indexed,
                        failed,
                        unavailable,
                        errors,
                    }));
                }
            })
            .map_err(|e| e.to_string())?;
        self.job = Some(IndexJob {
            cancel,
            completed,
            total,
            reported: None,
            result,
        });
        Ok(())
    }

    pub fn cancel_index(&mut self) -> bool {
        self.pending_refresh = None;
        self.job.take().is_some()
    }

    fn start_pending_refresh(&mut self) -> Result<(), String> {
        if let Some((root, sources)) = self.pending_refresh.take() {
            self.start_reimport_refresh(&root, sources)?;
        }
        Ok(())
    }

    pub fn poll_index(&mut self) -> Option<IndexUpdate> {
        let job = self.job.as_mut()?;
        match job.result.try_recv() {
            Ok(Err(error)) => {
                self.job.take();
                let error = match self.start_pending_refresh() {
                    Ok(()) => error,
                    Err(refresh) => format!("{error}. Queued registry refresh: {refresh}"),
                };
                Some(IndexUpdate::Failed(error))
            }
            Ok(Ok(mut result)) => {
                self.job.take();
                if result.changed && !result.discard {
                    self.dirty = true;
                    let previous = std::mem::replace(&mut self.registry, result.registry);
                    retire_registry(previous);
                    self.refresh_watch();
                } else {
                    retire_registry(result.registry);
                }
                if let Err(error) = self.start_pending_refresh() {
                    result
                        .errors
                        .push(format!("Queued registry refresh: {error}"));
                    result.failed += 1;
                }
                Some(IndexUpdate::Finished {
                    indexed: result.indexed,
                    failed: result.failed,
                    unavailable: result.unavailable,
                    errors: result.errors,
                })
            }
            Err(TryRecvError::Empty) => {
                let completed = job.completed.load(Ordering::Acquire);
                if job.reported == Some(completed) {
                    Some(IndexUpdate::Unchanged)
                } else {
                    job.reported = Some(completed);
                    Some(IndexUpdate::Running {
                        completed,
                        total: job.total,
                    })
                }
            }
            Err(TryRecvError::Disconnected) => {
                self.job.take();
                let refresh_error = self.start_pending_refresh().err();
                Some(IndexUpdate::Failed(format!(
                    "Project indexing stopped unexpectedly{}",
                    refresh_error.map_or(String::new(), |e| format!(" - {e}"))
                )))
            }
        }
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn focused(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    pub fn focus(&mut self, catalog: &ProjectCatalog, index: usize) -> Result<(), String> {
        let path = Self::relative_model(catalog, index)?;
        self.registry.find(&path)?;
        self.focused = Some(path);
        Ok(())
    }

    pub fn index(&mut self, root: &Path) -> Result<RegistryInspection, String> {
        if self.indexing() {
            return Err("Wait for project indexing or cancel it first".into());
        }
        let source = self
            .focused
            .as_deref()
            .ok_or("Click a project model first")?;
        let (result, changed) =
            Arc::make_mut(&mut self.registry).index_model_with_change(root, source)?;
        if changed {
            self.dirty = true;
            self.refresh_watch();
        }
        Ok(result)
    }

    pub fn report(&self) -> Result<String, String> {
        let path = self
            .focused
            .as_deref()
            .ok_or("Click a project model first")?;
        self.report_path(path)
    }

    pub fn report_path(&self, path: &str) -> Result<String, String> {
        let id = self
            .registry
            .find(path)?
            .ok_or("Index this project model first")?;
        let asset = &self.registry.assets()[&id];
        let mut text = format!("{} (ID {})\n\nDirect dependencies", path, id.value());
        for dep in asset.dependencies().iter().take(50) {
            text.push_str(&format!("\n{}", self.registry.assets()[dep].source()));
        }
        let affected = self.registry.affected_by(id)?;
        text.push_str(&format!("\n\nAffected assets ({})", affected.len()));
        for dependent in affected.iter().filter(|&&other| other != id).take(50) {
            text.push_str(&format!("\n{}", self.registry.assets()[dependent].source()));
        }
        if asset.dependencies().len() > 50 || affected.len() > 51 {
            text.push_str("\nAdditional entries omitted.");
        }
        Ok(text)
    }

    pub fn project_path(root: &Path, file: &Path) -> Result<String, String> {
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let file = file.canonicalize().map_err(|e| e.to_string())?;
        let relative = file
            .strip_prefix(root)
            .map_err(|_| "File is outside the project folder")?;
        relative
            .components()
            .map(|part| match part {
                Component::Normal(name) => name
                    .to_str()
                    .map(str::to_owned)
                    .ok_or("Path must be valid Unicode".into()),
                _ => Err("Invalid project path".into()),
            })
            .collect::<Result<Vec<_>, String>>()
            .map(|parts| parts.join("/"))
    }

    pub fn load(&mut self, path: &Path) -> Result<(), String> {
        if self.indexing() {
            return Err("Wait for project indexing or cancel it first".into());
        }
        let (registry, fingerprint) = AssetRegistry::load_with_fingerprint(path)?;
        let watch_root = self.watch_root.clone();
        self.stop_watch();
        self.changes.clear();
        self.pending_changes.clear();
        self.saved = Some(fingerprint);
        let previous = std::mem::replace(&mut self.registry, Arc::new(registry));
        retire_registry(previous);
        self.file = Some(path.to_owned());
        self.dirty = false;
        if let Some(root) = watch_root {
            if let Err(error) = self.start_watch(&root) {
                self.watch_error = Some(format!("Asset watch stopped: {error}"));
            }
        }
        Ok(())
    }

    /// Refuse to overwrite a registry changed since it was loaded or saved.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        if self.indexing() {
            return Err("Wait for project indexing or cancel it first".into());
        }
        let same_file = self.file.as_deref().is_some_and(|old| {
            old == path
                || old
                    .canonicalize()
                    .ok()
                    .zip(path.canonicalize().ok())
                    .is_some_and(|(a, b)| a == b)
        });
        if same_file {
            let current = AssetRegistry::file_fingerprint(path)?;
            if Some(current) != self.saved {
                return Err(
                    "Registry changed on disk. Load it or save to a different file.".into(),
                );
            }
        }
        self.saved = Some(self.registry.save_with_fingerprint(path)?);
        self.file = Some(path.to_owned());
        self.dirty = false;
        Ok(())
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn indexed(&self) -> bool {
        self.focused
            .as_deref()
            .and_then(|p| self.registry.find(p).ok().flatten())
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focused_index_publishes_only_after_background_completion() {
        let root = std::env::temp_dir().join(format!("gana-focused-index-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("model.gltf"),
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"missing.bin","byteLength":4}]}"#,
        )
        .unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.focus(&catalog, 0).unwrap();
        let original = Arc::clone(&editor.registry);
        editor.start_focused_index(&root).unwrap();
        assert!(Arc::ptr_eq(&original, &editor.registry));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match editor.poll_index() {
                Some(IndexUpdate::Finished {
                    indexed,
                    failed,
                    unavailable,
                    errors,
                }) => {
                    assert_eq!((indexed, failed, unavailable), (1, 0, 1));
                    assert!(errors.iter().any(|e| e.contains("missing.bin")));
                    break;
                }
                Some(IndexUpdate::Failed(error)) => panic!("{error}"),
                _ => {}
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(original.assets().is_empty());
        assert!(editor.registry.find("model.gltf").unwrap().is_some());
        assert!(editor.dirty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn paged_index_streams_models_and_preserves_registry_on_catalog_failure() {
        let root = std::env::temp_dir().join(format!("gana-paged-index-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("model.gltf"), r#"{"asset":{"version":"2.0"}}"#).unwrap();
        std::fs::write(root.join("sound.wav"), b"audio").unwrap();
        let index = root.join("sources.gana-catalog");
        gana_assets::PagedContentCatalog::build(&root, &index).unwrap();
        let mut registry = ProjectRegistry::default();
        let wait = |registry: &mut ProjectRegistry| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match registry.poll_index() {
                    Some(IndexUpdate::Finished {
                        indexed, failed, ..
                    }) => break Ok((indexed, failed)),
                    Some(IndexUpdate::Failed(error)) => break Err(error),
                    _ => {}
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        registry.start_paged_index(&index, &root, 2).unwrap();
        assert_eq!(wait(&mut registry).unwrap(), (1, 0));
        let previous = registry.registry.clone();
        std::fs::write(&index, b"broken").unwrap();
        registry.start_paged_index(&index, &root, 2).unwrap();
        assert!(wait(&mut registry).is_err());
        assert_eq!(registry.registry, previous);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn section_refresh_checks_fingerprint_before_indexing() {
        let root =
            std::env::temp_dir().join(format!("gana-section-registry-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let model = root.join("model.gltf");
        std::fs::write(
            &model,
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data.bin","byteLength":4}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("data.bin"), b"data").unwrap();
        let mut editor = ProjectRegistry::default();
        Arc::make_mut(&mut editor.registry)
            .index_model(&root, "model.gltf")
            .unwrap();
        let fingerprint = gana_assets::model_fingerprint(&model).unwrap();
        let finish = |editor: &mut ProjectRegistry| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match editor.poll_index() {
                    Some(IndexUpdate::Finished {
                        indexed, failed, ..
                    }) => break (indexed, failed),
                    Some(IndexUpdate::Failed(error)) => panic!("{error}"),
                    _ => {}
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([(
                    "model.gltf".into(),
                    RefreshExpectation::Fingerprint(fingerprint.clone()),
                )]),
            )
            .unwrap();
        assert_eq!(finish(&mut editor), (1, 0));
        let before = editor.registry.clone();
        std::fs::write(root.join("data.bin"), b"edit").unwrap();
        editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([(
                    "model.gltf".into(),
                    RefreshExpectation::Fingerprint(fingerprint),
                )]),
            )
            .unwrap();
        assert_eq!(finish(&mut editor), (0, 1));
        assert_eq!(editor.registry, before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reimport_refresh_updates_dependencies_and_rejects_stale_meshes() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-refresh-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let model = root.join("model.obj");
        let geometry = "v 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Paint\nf 1 2 3\n";
        std::fs::write(root.join("old.mtl"), "newmtl Paint\nKd 1 0 0\n").unwrap();
        std::fs::write(&model, format!("mtllib old.mtl\n{geometry}")).unwrap();
        let mut editor = ProjectRegistry::default();
        Arc::make_mut(&mut editor.registry)
            .index_model(&root, "model.obj")
            .unwrap();
        let old = editor.registry.find("old.mtl").unwrap().unwrap();
        let model_id = editor.registry.find("model.obj").unwrap().unwrap();
        let old_mesh = gana_assets::import_model_snapshot(&model).unwrap().0.id;
        std::fs::write(root.join("new.mtl"), "newmtl Paint\nKd 0 1 0\n").unwrap();
        std::fs::write(&model, format!("mtllib new.mtl\n{geometry}")).unwrap();
        let new_mesh = gana_assets::import_model_snapshot(&model).unwrap().0.id;
        assert_ne!(old_mesh, new_mesh);
        let finish = |editor: &mut ProjectRegistry| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                match editor.poll_index() {
                    Some(IndexUpdate::Finished {
                        indexed, failed, ..
                    }) => break (indexed, failed),
                    Some(IndexUpdate::Failed(error)) => panic!("{error}"),
                    _ => {}
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        assert!(editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([(
                    model.to_str().unwrap().into(),
                    RefreshExpectation::Mesh(new_mesh)
                )])
            )
            .unwrap());
        assert!(editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([("model.obj".into(), RefreshExpectation::Mesh(old_mesh))])
            )
            .unwrap());
        assert!(editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([("model.obj".into(), RefreshExpectation::Mesh(new_mesh))])
            )
            .unwrap());
        assert!(editor
            .start_reimport_refresh(
                &root.join("other"),
                BTreeMap::from([("model.obj".into(), RefreshExpectation::Mesh(new_mesh))])
            )
            .is_err());
        assert_eq!(finish(&mut editor), (1, 0));
        assert!(editor.indexing());
        assert_eq!(finish(&mut editor), (1, 0));
        let new = editor.registry.find("new.mtl").unwrap().unwrap();
        assert!(editor
            .registry
            .affected_by(new)
            .unwrap()
            .contains(&model_id));
        assert!(!editor
            .registry
            .affected_by(old)
            .unwrap()
            .contains(&model_id));
        assert!(editor.dirty());
        let before = editor.registry.clone();
        assert!(editor
            .start_reimport_refresh(
                &root,
                BTreeMap::from([("model.obj".into(), RefreshExpectation::Mesh(old_mesh))])
            )
            .unwrap());
        assert_eq!(finish(&mut editor), (0, 1));
        assert_eq!(editor.registry, before);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn watched_dependency_changes_report_affected_models() {
        let root = std::env::temp_dir().join(format!("gana-editor-watch-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("model.gltf"),
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data.bin","byteLength":4}]}"#,
        )
        .unwrap();
        std::fs::write(root.join("data.bin"), b"data").unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.focus(&catalog, 0).unwrap();
        editor.index(&root).unwrap();
        editor.watch =
            Some(AssetWatch::start(&root, &editor.registry, Duration::from_millis(50)).unwrap());
        editor.watch_root = Some(root.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match editor.poll_watch() {
                WatchUpdate::Ready => break,
                WatchUpdate::Unchanged => {}
                _ => panic!("Unexpected watcher state"),
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(root.join("data.bin"), b"changed data").unwrap();
        loop {
            match editor.poll_watch() {
                WatchUpdate::Changed(1) => break,
                WatchUpdate::Unchanged => {}
                _ => panic!("Unexpected watcher state"),
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let report = editor.change_report().unwrap();
        assert!(report.contains("data.bin") && report.contains("model.gltf"));
        assert!(editor
            .pending_affected_paths()
            .unwrap()
            .iter()
            .any(|p| p == "model.gltf"));
        editor.clear_pending_changes();
        assert!(!editor.has_pending_changes());
        std::fs::write(root.join("data.bin"), b"changed again, longer data").unwrap();
        loop {
            match editor.poll_watch() {
                WatchUpdate::Changed(1) => break,
                WatchUpdate::Unchanged => {}
                _ => panic!("Unexpected repeated watcher state"),
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(editor.has_pending_changes());
        assert!(editor
            .pending_affected_paths()
            .unwrap()
            .iter()
            .any(|p| p == "model.gltf"));
        editor.dismiss_changes();
        assert!(editor.change_report().unwrap().contains("No indexed"));
        editor.stop_watch();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn background_index_publishes_valid_models_and_reports_failures() {
        let root = std::env::temp_dir().join(format!("gana-index-batch-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("good.gltf"), r#"{"asset":{"version":"2.0"}}"#).unwrap();
        std::fs::write(root.join("bad.gltf"), b"invalid").unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.start_index(&catalog).unwrap();
        assert!(editor.start_index(&catalog).is_err());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match editor.poll_index().unwrap() {
                IndexUpdate::Running { .. } | IndexUpdate::Unchanged => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                IndexUpdate::Finished {
                    indexed, failed, ..
                } => {
                    assert_eq!((indexed, failed), (1, 1));
                    break;
                }
                IndexUpdate::Failed(error) => panic!("{error}"),
            }
        }
        assert!(editor.dirty());
        assert!(editor.report_path("good.gltf").is_ok());
        assert!(editor.report_path("bad.gltf").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelling_index_preserves_the_previous_registry() {
        let root = std::env::temp_dir().join(format!("gana-index-cancel-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("model.gltf"), r#"{"asset":{"version":"2.0"}}"#).unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.start_index(&catalog).unwrap();
        assert!(editor.cancel_index());
        assert!(editor.poll_index().is_none());
        assert!(!editor.dirty());
        assert!(editor.report_path("model.gltf").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_detects_external_changes_without_losing_edits() {
        let root =
            std::env::temp_dir().join(format!("gana-editor-registry-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("model.gltf"), r#"{"asset":{"version":"2.0"}}"#).unwrap();
        let catalog = gana_assets::scan_asset_folder(&root).unwrap();
        let mut editor = ProjectRegistry::default();
        editor.focus(&catalog, 0).unwrap();
        editor.index(&root).unwrap();
        assert!(editor.dirty());
        assert!(editor.report().unwrap().contains("Affected assets"));
        let path = root.join("registry");
        editor.save(&path).unwrap();
        assert!(!editor.dirty());
        let mut external = AssetRegistry::load(&path).unwrap();
        external.register("external").unwrap();
        external.save(&path).unwrap();
        assert!(editor.save(&path).is_err());
        assert!(AssetRegistry::load(&path)
            .unwrap()
            .find("external")
            .unwrap()
            .is_some());
        editor.load(&path).unwrap();
        assert!(editor.indexed());
        std::fs::remove_dir_all(root).unwrap();
    }
}
