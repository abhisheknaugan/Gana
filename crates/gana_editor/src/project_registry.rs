//! Explicit editor operations for the project asset registry.
use gana_assets::{AssetRegistry, ProjectCatalog, RegistryInspection};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

struct IndexJob {
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    reported: Option<usize>,
    result: Receiver<IndexResult>,
}

impl Drop for IndexJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct IndexResult {
    registry: AssetRegistry,
    indexed: usize,
    failed: usize,
    unavailable: usize,
    errors: Vec<String>,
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

#[derive(Default)]
pub struct ProjectRegistry {
    registry: AssetRegistry,
    file: Option<PathBuf>,
    saved: Option<AssetRegistry>,
    focused: Option<String>,
    dirty: bool,
    job: Option<IndexJob>,
}

impl ProjectRegistry {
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
            .collect::<Result<Vec<_>, _>>()?;
        if paths.is_empty() {
            return Err("No project models to index".into());
        }
        let total = paths.len();
        let root = catalog.root.clone();
        let mut registry = self.registry.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let completed = Arc::new(AtomicUsize::new(0));
        let worker_cancel = Arc::clone(&cancel);
        let worker_completed = Arc::clone(&completed);
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-project-index".into())
            .spawn(move || {
                let mut indexed = 0;
                let mut failed = 0;
                let mut unavailable = 0;
                let mut errors = Vec::new();
                for path in paths {
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    match registry.index_gltf(&root, &path) {
                        Ok(inspection) => {
                            indexed += 1;
                            unavailable += inspection.unavailable.len();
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
                    let _ = sender.send(IndexResult {
                        registry,
                        indexed,
                        failed,
                        unavailable,
                        errors,
                    });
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
        self.job.take().is_some()
    }

    pub fn poll_index(&mut self) -> Option<IndexUpdate> {
        let job = self.job.as_mut()?;
        match job.result.try_recv() {
            Ok(result) => {
                self.job.take();
                self.dirty |= self.registry != result.registry;
                self.registry = result.registry;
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
                Some(IndexUpdate::Failed(
                    "Project indexing stopped unexpectedly".into(),
                ))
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
        let before = self.registry.clone();
        let result = self.registry.index_gltf(root, source)?;
        self.dirty |= self.registry != before;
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
        let registry = AssetRegistry::load(path)?;
        self.saved = Some(registry.clone());
        self.registry = registry;
        self.file = Some(path.to_owned());
        self.dirty = false;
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
            let current = AssetRegistry::load(path)?;
            if Some(&current) != self.saved.as_ref() {
                return Err(
                    "Registry changed on disk. Load it or save to a different file.".into(),
                );
            }
        }
        self.registry.save(path)?;
        self.saved = Some(self.registry.clone());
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
