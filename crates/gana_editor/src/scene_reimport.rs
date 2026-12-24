//! Dependency-directed scene reimport, with stale-source checks before applying results.
use gana_core::{AssetSource, MeshAsset, Scene};
use gana_runtime::HlodGroup;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

const MAX_BATCH: usize = 32;
pub type ReimportResults = Vec<(AssetSource, Result<MeshAsset, String>)>;

// Resolve existing ancestors as well as missing files, so deletions can be
// reported without allowing paths through symlinks outside the project.
fn project_path(root: &Path, path: &Path) -> Option<PathBuf> {
    let path = root.join(path);
    let mut ancestor = path.as_path();
    let mut suffix = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(resolved) => {
                let resolved = suffix
                    .iter()
                    .rev()
                    .fold(resolved, |p, part: &std::ffi::OsString| p.join(part));
                return resolved.starts_with(root).then_some(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                suffix.push(ancestor.file_name()?.to_owned());
                ancestor = ancestor.parent()?;
            }
            Err(_) => return None,
        }
    }
}

pub fn plan(root: &Path, paths: &[String], scene: &Scene) -> Result<Vec<AssetSource>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut models = BTreeSet::new();
    for path in paths {
        let path = root.join(path);
        if !path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("gltf")
                || e.eq_ignore_ascii_case("glb")
                || e.eq_ignore_ascii_case("obj")
        }) {
            continue;
        }
        if let Some(path) = project_path(&root, &path) {
            models.insert(path);
        }
    }
    let mut sources: Vec<_> = scene
        .asset_sources
        .iter()
        .filter(|source| {
            project_path(&root, Path::new(&source.path)).is_some_and(|path| models.contains(&path))
        })
        .cloned()
        .collect();
    sources.sort_by_key(|source| source.id);
    if sources.len() > MAX_BATCH {
        return Err(format!("{} scene sources are affected. Reimport individual sources in batches of at most {MAX_BATCH}.", sources.len()));
    }
    Ok(sources)
}

pub struct ReimportJob {
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    reported: usize,
    result: Receiver<ReimportResults>,
}

impl Drop for ReimportJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl ReimportJob {
    pub fn start(root: &Path, sources: Vec<AssetSource>) -> Result<Self, String> {
        if sources.is_empty() || sources.len() > MAX_BATCH {
            return Err("No eligible sources or batch is too large".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let total = sources.len();
        let completed = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&completed);
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-scene-reimport".into())
            .spawn(move || {
                let mut results = Vec::new();
                for source in sources {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    let asset = match Path::new(&source.path).canonicalize() {
                        Ok(path) if path.starts_with(&root) => gana_assets::import_model(&path),
                        _ => Err("Source is missing or outside the project folder".into()),
                    };
                    results.push((source, asset));
                    progress.fetch_add(1, Ordering::Release);
                }
                if !stop.load(Ordering::Acquire) {
                    let _ = sender.send(results);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            completed,
            total,
            reported: 0,
            result,
        })
    }

    /// Report only changes so the editor can leave other status messages undisturbed.
    pub fn take_progress(&mut self) -> Option<(usize, usize)> {
        let completed = self.completed.load(Ordering::Acquire);
        if completed == self.reported {
            return None;
        }
        self.reported = completed;
        Some((completed, self.total))
    }

    pub fn poll(&self) -> Result<Option<ReimportResults>, String> {
        match self.result.try_recv() {
            Ok(results) => Ok(Some(results)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("Scene reimport worker stopped".into()),
        }
    }
}

#[derive(Default)]
pub struct ReimportSummary {
    pub applied: usize,
    pub unchanged: usize,
    pub skipped: Vec<String>,
    pub lods_removed: usize,
    pub stale_hlod: BTreeSet<u64>,
}

/// Apply valid results to a copy of the current scene. Failed or changed sources remain intact.
pub fn apply(
    scene: &Scene,
    groups: &[HlodGroup],
    results: ReimportResults,
) -> (Scene, ReimportSummary) {
    let mut next = scene.clone();
    let mut summary = ReimportSummary::default();
    for (expected, result) in results {
        if !next.asset_sources.iter().any(|s| s == &expected) {
            summary
                .skipped
                .push(format!("{}: scene source changed", expected.path));
            continue;
        }
        let asset = match result {
            Ok(asset) => asset,
            Err(error) => {
                summary.skipped.push(format!("{}: {error}", expected.path));
                continue;
            }
        };
        if asset.id == expected.mesh {
            summary.unchanged += 1;
            continue;
        }
        if groups.iter().any(|g| g.proxy_mesh == expected.mesh) {
            summary
                .skipped
                .push(format!("{}: used as an HLOD proxy", expected.path));
            continue;
        }
        let objects: BTreeSet<_> = next
            .objects
            .iter()
            .filter(|o| o.mesh == Some(expected.mesh))
            .map(|o| o.id)
            .collect();
        let mut affected_groups = BTreeSet::new();
        for group in groups
            .iter()
            .filter(|g| g.objects.iter().any(|id| objects.contains(id)))
        {
            let mut current = Some(group.id);
            while let Some(id) = current {
                if !affected_groups.insert(id) {
                    break;
                }
                current = groups.iter().find(|g| g.id == id).and_then(|g| g.parent);
            }
        }
        let before = next.lod_chains.len();
        match next.reimport_source(expected.id, asset, expected.path.clone()) {
            Ok(()) => {
                summary.applied += 1;
                summary.lods_removed += before - next.lod_chains.len();
                summary.stale_hlod.extend(affected_groups);
            }
            Err(error) => summary.skipped.push(format!("{}: {error}", expected.path)),
        }
    }
    (next, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Mesh;

    fn asset(size: f32) -> MeshAsset {
        MeshAsset::new(
            "triangle".into(),
            Mesh::new(
                vec![[0., 0., 0.], [size, 0., 0.], [0., 1., 0.]],
                vec![[0, 1, 2]],
            )
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn apply_preserves_changed_sources_and_protects_proxies() {
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1.)).unwrap();
        let id = scene.register_source(mesh, "model.gltf".into()).unwrap();
        let source = scene.asset_sources[0].clone();
        let mut stale = source.clone();
        stale.path = "old.gltf".into();
        let (next, result) = apply(&scene, &[], vec![(stale, Ok(asset(2.)))]);
        assert_eq!(result.applied, 0);
        assert_eq!(next.asset_sources[0].id, id);
        let group = HlodGroup {
            id: 1,
            parent: None,
            objects: vec![],
            proxy_mesh: mesh,
            transform: Default::default(),
            min_distance: 10.,
        };
        let (_, result) = apply(&scene, &[group], vec![(source.clone(), Ok(asset(2.)))]);
        assert_eq!(result.applied, 0);
        let (next, result) = apply(&scene, &[], vec![(source, Ok(asset(2.)))]);
        assert_eq!(result.applied, 1);
        assert_ne!(next.asset_sources[0].mesh, mesh);
    }

    #[test]
    fn plan_matches_only_affected_project_models_in_scene() {
        let root = std::env::temp_dir().join(format!("gana-reimport-plan-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let model = root.join("model.gltf");
        std::fs::write(&model, b"fixture").unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1.)).unwrap();
        scene
            .register_source(mesh, model.to_str().unwrap().into())
            .unwrap();
        assert!(plan(&root, &["other.gltf".into()], &scene)
            .unwrap()
            .is_empty());
        assert_eq!(
            plan(&root, &["model.gltf".into()], &scene).unwrap().len(),
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleted_models_remain_in_plan_without_allowing_external_paths() {
        let root =
            std::env::temp_dir().join(format!("gana-reimport-deleted-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1.)).unwrap();
        let missing = root.join("missing/model.gltf");
        scene
            .register_source(mesh, missing.to_str().unwrap().into())
            .unwrap();
        assert_eq!(
            plan(&root, &["missing/model.gltf".into()], &scene)
                .unwrap()
                .len(),
            1
        );
        let outside = root.join("../outside.gltf");
        assert!(project_path(&root.canonicalize().unwrap(), &outside).is_none());
        let job = ReimportJob::start(&root, scene.asset_sources.clone()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(results) = job.poll().unwrap() {
                let (next, summary) = apply(&scene, &[], results);
                assert_eq!(summary.skipped.len(), 1);
                assert_eq!(next.asset_sources, scene.asset_sources);
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reimport_marks_ancestor_proxies_for_rebuild() {
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1.)).unwrap();
        let proxy = scene.add_asset(asset(3.)).unwrap();
        scene.register_source(mesh, "model.gltf".into()).unwrap();
        scene.objects.push(gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Source".into(),
            transform: Default::default(),
        });
        let groups = vec![
            HlodGroup {
                id: 1,
                parent: None,
                objects: vec![],
                proxy_mesh: proxy,
                transform: Default::default(),
                min_distance: 100.,
            },
            HlodGroup {
                id: 2,
                parent: Some(1),
                objects: vec![1],
                proxy_mesh: proxy,
                transform: Default::default(),
                min_distance: 50.,
            },
        ];
        let source = scene.asset_sources[0].clone();
        let (_, summary) = apply(&scene, &groups, vec![(source, Ok(asset(2.)))]);
        assert_eq!(summary.stale_hlod, BTreeSet::from([1, 2]));
    }

    #[test]
    fn worker_skips_unchanged_content_and_reports_missing_sources() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets")
            .canonicalize()
            .unwrap();
        let path = root.join("pyramid.gltf");
        let mesh = gana_assets::import_gltf(&path).unwrap();
        let mut scene = Scene::default();
        let mesh_id = scene.add_asset(mesh).unwrap();
        scene
            .register_source(mesh_id, path.to_str().unwrap().into())
            .unwrap();
        let source = scene.asset_sources[0].clone();
        let mut missing = source.clone();
        missing.id += 1;
        missing.path = root.join("missing.gltf").to_string_lossy().into_owned();
        let mut job = ReimportJob::start(&root, vec![source, missing]).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let results = loop {
            if let Some(results) = job.poll().unwrap() {
                break results;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (_, summary) = apply(&scene, &[], results);
        assert_eq!(job.take_progress(), Some((2, 2)));
        assert_eq!(job.take_progress(), None);
        assert_eq!(summary.applied, 0);
        assert_eq!(summary.unchanged, 1);
        assert_eq!(summary.skipped.len(), 1);
    }

    #[test]
    fn indexed_model_change_updates_linked_scene_instances() {
        let root =
            std::env::temp_dir().join(format!("gana-reimport-integration-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
        let model = root.join("model.gltf");
        std::fs::copy(fixture, &model).unwrap();
        let mut registry = gana_assets::AssetRegistry::default();
        let indexed = registry.index_gltf(&root, "model.gltf").unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(gana_assets::import_gltf(&model).unwrap())
            .unwrap();
        scene
            .register_source(mesh, model.to_str().unwrap().into())
            .unwrap();
        scene.objects.push(gana_core::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Instance".into(),
            transform: Default::default(),
        });
        let text = std::fs::read_to_string(&model).unwrap();
        let changed = text.replace("\"mesh\": 0", "\"mesh\": 0, \"scale\": [2, 2, 2]");
        assert_ne!(text, changed);
        std::fs::write(&model, changed).unwrap();
        let paths: Vec<_> = registry
            .affected_by(indexed.source)
            .unwrap()
            .iter()
            .map(|id| registry.assets()[id].source().to_owned())
            .collect();
        let sources = plan(&root, &paths, &scene).unwrap();
        assert_eq!(sources.len(), 1);
        let job = ReimportJob::start(&root, sources).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let results = loop {
            if let Some(results) = job.poll().unwrap() {
                break results;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (next, summary) = apply(&scene, &[], results);
        assert_eq!(summary.applied, 1);
        assert_ne!(next.objects[0].mesh, Some(mesh));
        assert_eq!(next.objects[0].mesh, Some(next.asset_sources[0].mesh));
        std::fs::remove_dir_all(root).unwrap();
    }
}
