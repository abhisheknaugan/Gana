//! Dependency-directed scene reimport, with stale-source checks before applying results.
use gana_core::{AssetSource, MeshAsset, Scene};
use gana_runtime::HlodGroup;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

const MAX_BATCH: usize = 32;
const MAX_SOURCES: usize = 1024;
pub type ReimportResults = Vec<(AssetSource, Result<MeshAsset, String>)>;
pub type SectionResults = Vec<(Vec<AssetSource>, Result<(Vec<MeshAsset>, String), String>)>;

fn import_if_unchanged(
    path: &Path,
    import: impl FnOnce(&Path) -> Result<(MeshAsset, String), String>,
) -> Result<MeshAsset, String> {
    let (asset, fingerprint) = import(path)?;
    if gana_assets::model_fingerprint(path)? != fingerprint {
        return Err("Model or dependency changed during import; retry reimport".into());
    }
    Ok(asset)
}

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
    let count = source_groups(sources.clone()).len();
    if count > MAX_SOURCES {
        return Err(format!(
            "{} scene sources are affected. Narrow the selection to at most {MAX_SOURCES}.",
            count
        ));
    }
    Ok(sources)
}

fn source_groups(sources: Vec<AssetSource>) -> Vec<Vec<AssetSource>> {
    let mut sections: BTreeMap<String, Vec<AssetSource>> = BTreeMap::new();
    let mut groups = Vec::new();
    for source in sources {
        if source.section.is_some() {
            sections
                .entry(source.path.clone())
                .or_default()
                .push(source);
        } else {
            groups.push(vec![source]);
        }
    }
    groups.extend(sections.into_values());
    groups.sort_by_key(|group| group.iter().map(|s| s.id).min().unwrap_or(0));
    groups
}

pub struct ReimportJob {
    cancel: Arc<AtomicBool>,
    completed: Arc<AtomicUsize>,
    total: usize,
    reported: usize,
    result: Receiver<ReimportBatch>,
    summary: ReimportSummary,
}

pub struct ReimportBatch {
    pub results: ReimportResults,
    pub sections: SectionResults,
    pub last: bool,
}

impl Drop for ReimportJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl ReimportJob {
    pub fn start(root: &Path, sources: Vec<AssetSource>) -> Result<Self, String> {
        let groups = source_groups(sources);
        if groups.is_empty() || groups.len() > MAX_SOURCES {
            return Err("No eligible sources or batch is too large".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let total = groups.len();
        let completed = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&completed);
        // Bound the number of decoded batches waiting for the editor thread.
        let (sender, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("gana-scene-reimport".into())
            .spawn(move || {
                let mut batches: Vec<Vec<Vec<AssetSource>>> = Vec::new();
                let mut current = Vec::new();
                for group in groups {
                    if group[0].section.is_some() {
                        if !current.is_empty() {
                            batches.push(std::mem::take(&mut current));
                        }
                        batches.push(vec![group]);
                    } else {
                        current.push(group);
                        if current.len() == MAX_BATCH {
                            batches.push(std::mem::take(&mut current));
                        }
                    }
                }
                if !current.is_empty() {
                    batches.push(current);
                }
                let batch_count = batches.len();
                for (index, batch) in batches.into_iter().enumerate() {
                    let mut results = Vec::new();
                    let mut sections = Vec::new();
                    for group in batch {
                        if stop.load(Ordering::Acquire) {
                            return;
                        }
                        let source = &group[0];
                        if source.section.is_some() {
                            let result = match root.join(&source.path).canonicalize() {
                                Ok(path) if path.starts_with(&root) => {
                                    gana_assets::import_model_sections_snapshot(&path)
                                }
                                _ => Err("Source is missing or outside the project folder".into()),
                            };
                            sections.push((group, result));
                            progress.fetch_add(1, Ordering::Release);
                            continue;
                        }
                        let asset = match root.join(&source.path).canonicalize() {
                            Ok(path) if path.starts_with(&root) => {
                                import_if_unchanged(&path, gana_assets::import_model_snapshot)
                            }
                            _ => Err("Source is missing or outside the project folder".into()),
                        };
                        results.push((source.clone(), asset));
                        progress.fetch_add(1, Ordering::Release);
                    }
                    if stop.load(Ordering::Acquire)
                        || sender
                            .send(ReimportBatch {
                                results,
                                sections,
                                last: index + 1 == batch_count,
                            })
                            .is_err()
                    {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            completed,
            total,
            reported: 0,
            result,
            summary: ReimportSummary::default(),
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

    pub fn poll(&self) -> Result<Option<ReimportBatch>, String> {
        match self.result.try_recv() {
            Ok(results) => Ok(Some(results)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("Scene reimport worker stopped".into()),
        }
    }

    pub fn record(&mut self, batch: ReimportSummary) {
        self.summary.applied += batch.applied;
        self.summary.unchanged += batch.unchanged;
        self.summary.lods_removed += batch.lods_removed;
        self.summary.skipped.extend(batch.skipped);
        self.summary.stale_hlod.extend(batch.stale_hlod);
    }

    pub fn take_summary(&mut self) -> ReimportSummary {
        std::mem::take(&mut self.summary)
    }
}

#[derive(Default)]
pub struct ReimportSummary {
    pub applied: usize,
    pub unchanged: usize,
    pub skipped: Vec<String>,
    pub lods_removed: usize,
    pub stale_hlod: BTreeSet<u64>,
    /// Scene links and resulting mesh IDs eligible for registry refresh.
    pub refreshed_sources: BTreeMap<String, crate::project_registry::RefreshExpectation>,
}

fn affected_hlod(scene: &Scene, groups: &[HlodGroup], meshes: &BTreeSet<u64>) -> BTreeSet<u64> {
    let objects: BTreeSet<_> = scene
        .objects
        .iter()
        .filter(|o| o.mesh.is_some_and(|m| meshes.contains(&m)))
        .map(|o| o.id)
        .collect();
    let mut affected = BTreeSet::new();
    for group in groups
        .iter()
        .filter(|g| g.objects.iter().any(|id| objects.contains(id)))
    {
        let mut current = Some(group.id);
        while let Some(id) = current {
            if !affected.insert(id) {
                break;
            }
            current = groups.iter().find(|g| g.id == id).and_then(|g| g.parent);
        }
    }
    affected
}

pub fn apply_sections(
    scene: &mut Scene,
    groups: &[HlodGroup],
    results: SectionResults,
    summary: &mut ReimportSummary,
) {
    for (expected, result) in results {
        let Some(first) = expected.first() else {
            continue;
        };
        let path = first.path.clone();
        let current: BTreeMap<_, _> = scene
            .asset_sources
            .iter()
            .filter(|s| s.path == path)
            .map(|s| (s.id, s))
            .collect();
        if current.len() != expected.len()
            || expected
                .iter()
                .any(|s| current.get(&s.id).copied() != Some(s))
        {
            summary
                .skipped
                .push(format!("{path}: scene section group changed"));
            continue;
        }
        let (assets, fingerprint) = match result {
            Ok(result) => result,
            Err(error) => {
                summary.skipped.push(format!("{path}: {error}"));
                continue;
            }
        };
        let changed: BTreeSet<_> = expected
            .iter()
            .filter(|s| {
                s.section
                    .and_then(|part| assets.get(part.index as usize))
                    .is_some_and(|a| a.id != s.mesh)
            })
            .map(|s| s.mesh)
            .collect();
        if groups.iter().any(|g| changed.contains(&g.proxy_mesh)) {
            summary
                .skipped
                .push(format!("{path}: used as an HLOD proxy"));
            continue;
        }
        let affected = affected_hlod(scene, groups, &changed);
        let before = scene.lod_chains.len();
        match scene.reimport_source_sections(first.id, assets, path.clone()) {
            Ok(()) => {
                if changed.is_empty() {
                    summary.unchanged += 1;
                } else {
                    summary.applied += 1;
                    summary.lods_removed += before - scene.lod_chains.len();
                    summary.stale_hlod.extend(affected);
                }
                summary.refreshed_sources.insert(
                    path,
                    crate::project_registry::RefreshExpectation::Fingerprint(fingerprint),
                );
            }
            Err(error) => summary.skipped.push(format!("{path}: {error}")),
        }
    }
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
            summary.refreshed_sources.insert(
                expected.path,
                crate::project_registry::RefreshExpectation::Mesh(expected.mesh),
            );
            continue;
        }
        if groups.iter().any(|g| g.proxy_mesh == expected.mesh) {
            summary
                .skipped
                .push(format!("{}: used as an HLOD proxy", expected.path));
            continue;
        }
        let affected_groups = affected_hlod(&next, groups, &BTreeSet::from([expected.mesh]));
        let before = next.lod_chains.len();
        let new_mesh = asset.id;
        match next.reimport_source(expected.id, asset, expected.path.clone()) {
            Ok(()) => {
                summary.applied += 1;
                summary.lods_removed += before - next.lod_chains.len();
                summary.stale_hlod.extend(affected_groups);
                summary.refreshed_sources.insert(
                    expected.path,
                    crate::project_registry::RefreshExpectation::Mesh(new_mesh),
                );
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
    use std::time::Duration;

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
    fn grouped_worker_applies_once_and_rejects_stale_links() {
        let root =
            std::env::temp_dir().join(format!("gana-editor-section-group-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let model = r#"{"asset":{"version":"2.0"},"meshes":[{"primitives":[{"attributes":{"POSITION":0}},{"attributes":{"POSITION":1}}]}],"buffers":[{"uri":"geometry.bin","byteLength":72}],"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}]}"#;
        std::fs::write(root.join("model.gltf"), model).unwrap();
        let geometry = |size: f32| {
            [
                0., 0., 0., size, 0., 0., 0., 1., 0., 0., 0., 1., size, 0., 1., 0., 1., 1.,
            ]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()
        };
        std::fs::write(root.join("geometry.bin"), geometry(1.)).unwrap();
        let mut scene = Scene::default();
        let sections = gana_assets::import_gltf_sections(&root.join("model.gltf")).unwrap();
        for (index, asset) in sections.into_iter().enumerate() {
            let mesh = scene.add_asset(asset).unwrap();
            scene
                .register_source_part(
                    mesh,
                    "model.gltf".into(),
                    Some(gana_core::SourceSection {
                        index: index as u32,
                        count: 2,
                    }),
                )
                .unwrap();
        }
        std::fs::write(root.join("geometry.bin"), geometry(2.)).unwrap();
        let sources = plan(&root, &["model.gltf".into()], &scene).unwrap();
        let mut job = ReimportJob::start(&root, sources).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let batch = loop {
            if let Some(batch) = job.poll().unwrap() {
                break batch;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(batch.last);
        assert!(batch.results.is_empty());
        assert_eq!(batch.sections.len(), 1);
        assert_eq!(job.take_progress(), Some((1, 1)));
        let mut stale = scene.clone();
        stale.asset_sources[0].path = "other.gltf".into();
        let mut summary = ReimportSummary::default();
        apply_sections(&mut stale, &[], batch.sections.clone(), &mut summary);
        assert_eq!(summary.skipped.len(), 1);
        let old = scene.asset_sources.clone();
        let mut summary = ReimportSummary::default();
        apply_sections(&mut scene, &[], batch.sections, &mut summary);
        assert_eq!(summary.applied, 1);
        assert!(scene
            .asset_sources
            .iter()
            .zip(old)
            .all(|(a, b)| a.mesh != b.mesh));
        assert!(matches!(
            summary.refreshed_sources.get("model.gltf"),
            Some(crate::project_registry::RefreshExpectation::Fingerprint(_))
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reimport_rejects_files_changed_during_conversion() {
        let root =
            std::env::temp_dir().join(format!("gana-reimport-changing-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("model.gltf");
        let source = include_str!("../../../examples/assets/pyramid.gltf");
        std::fs::write(&path, source).unwrap();
        assert!(import_if_unchanged(&path, gana_assets::import_model_snapshot).is_ok());
        let result = import_if_unchanged(&path, |path| {
            let snapshot = gana_assets::import_model_snapshot(path)?;
            std::fs::write(path, format!("{source} ")).unwrap();
            Ok(snapshot)
        });
        assert!(result.unwrap_err().contains("changed during import"));
        std::fs::remove_dir_all(root).unwrap();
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
            if let Some(batch) = job.poll().unwrap() {
                assert!(batch.last);
                let (next, summary) = apply(&scene, &[], batch.results);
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
    fn large_reimport_streams_bounded_batches_in_source_order() {
        let root =
            std::env::temp_dir().join(format!("gana-reimport-batches-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset(1.)).unwrap();
        scene
            .register_source(mesh, root.join("0.gltf").to_str().unwrap().into())
            .unwrap();
        let template = scene.asset_sources[0].clone();
        let mut paths = Vec::new();
        for i in 0..70 {
            let path = format!("{i}.gltf");
            paths.push(path.clone());
            if i > 0 {
                let mut source = template.clone();
                source.id = template.id + i;
                source.path = root.join(path).to_str().unwrap().into();
                scene.asset_sources.push(source);
            }
        }
        scene.asset_sources.reverse();
        let sources = plan(&root, &paths, &scene).unwrap();
        assert_eq!(sources.len(), 70);
        let mut job = ReimportJob::start(&root, sources).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut sizes = Vec::new();
        let mut ids = Vec::new();
        loop {
            if let Some(batch) = job.poll().unwrap() {
                sizes.push(batch.results.len());
                ids.extend(batch.results.iter().map(|(source, _)| source.id));
                let (next, summary) = apply(&scene, &[], batch.results);
                assert_eq!(next.asset_sources, scene.asset_sources);
                job.record(summary);
                if batch.last {
                    break;
                }
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(sizes, vec![32, 32, 6]);
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(job.take_summary().skipped.len(), 70);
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
            if let Some(batch) = job.poll().unwrap() {
                assert!(batch.last);
                break batch.results;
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
    fn worker_resolves_relative_sources_against_project_root() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gana-relative-reimport-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
        std::fs::copy(fixture, root.join("model.gltf")).unwrap();
        let mesh = gana_assets::import_gltf(&root.join("model.gltf")).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(mesh).unwrap();
        scene.register_source(mesh, "model.gltf".into()).unwrap();
        let mut outside = scene.asset_sources[0].clone();
        outside.id += 1;
        outside.path = "../outside.gltf".into();
        let sources = plan(&root, &["model.gltf".into()], &scene).unwrap();
        assert_eq!(sources.len(), 1);
        let job = ReimportJob::start(&root, vec![sources[0].clone(), outside]).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let batch = loop {
            if let Some(batch) = job.poll().unwrap() {
                break batch;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(batch.results[0].1.is_ok());
        assert!(batch.results[1].1.is_err());
        let (_, summary) = apply(&scene, &[], batch.results);
        assert_eq!(summary.unchanged, 1);
        assert_eq!(summary.skipped.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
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
            if let Some(batch) = job.poll().unwrap() {
                assert!(batch.last);
                break batch.results;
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
