//! Apply dependency-triggered model imports as one in-memory transaction.
use crate::{import_model_snapshot, model_fingerprint, AssetId, AssetRegistry};
use gana_core::Scene;
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelReimportPlan {
    pub registry_id: AssetId,
    pub scene_source: u64,
    /// Portable project-relative registry path used to read the model.
    pub path: String,
    pub old_mesh: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelReimport {
    pub plan: ModelReimportPlan,
    pub new_mesh: u64,
    pub fingerprint: String,
}

/// Find scene model sources affected by changed registry files, in source-ID order.
/// Sources without a matching portable registry path are outside this plan.
pub fn plan_model_reimports(
    registry: &AssetRegistry,
    scene: &Scene,
    changed: impl IntoIterator<Item = AssetId>,
) -> Result<Vec<ModelReimportPlan>, String> {
    plan_with_root(None, registry, scene, changed)
}

/// Also match legacy absolute scene links inside the project. Paths outside the
/// project and links through external symlinks are excluded.
pub fn plan_model_reimports_in_project(
    root: &Path,
    registry: &AssetRegistry,
    scene: &Scene,
    changed: impl IntoIterator<Item = AssetId>,
) -> Result<Vec<ModelReimportPlan>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    plan_with_root(Some(&root), registry, scene, changed)
}

fn project_relative(root: &Path, path: &Path) -> Option<String> {
    // Resolve existing ancestors so a missing source can still be planned.
    let mut ancestor = path;
    let mut suffix = Vec::new();
    let resolved = loop {
        match ancestor.canonicalize() {
            Ok(path) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                suffix.push(ancestor.file_name()?.to_owned());
                ancestor = ancestor.parent()?;
            }
            Err(_) => return None,
        }
    };
    let resolved: PathBuf = suffix.iter().rev().fold(resolved, |p, part| p.join(part));
    let parts = resolved
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

fn plan_with_root(
    root: Option<&Path>,
    registry: &AssetRegistry,
    scene: &Scene,
    changed: impl IntoIterator<Item = AssetId>,
) -> Result<Vec<ModelReimportPlan>, String> {
    let affected = registry.affected_by_many(changed)?;
    let mut plans = Vec::new();
    for source in &scene.asset_sources {
        let path = if Path::new(&source.path).is_absolute() {
            root.and_then(|root| project_relative(root, Path::new(&source.path)))
        } else {
            Some(source.path.clone())
        };
        let Some(id) = path
            .as_deref()
            .and_then(|path| registry.find(path).ok().flatten())
        else {
            continue;
        };
        let path = registry.assets()[&id].source();
        let model = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| {
                ["gltf", "glb", "obj"]
                    .iter()
                    .any(|ext| s.eq_ignore_ascii_case(ext))
            });
        if affected.contains(&id) && model {
            if source.section.is_some() {
                return Err("Sectioned models require a grouped source reimport".into());
            }
            plans.push(ModelReimportPlan {
                registry_id: id,
                scene_source: source.id,
                path: path.to_owned(),
                old_mesh: source.mesh,
            });
        }
    }
    plans.sort_by_key(|p| p.scene_source);
    Ok(plans)
}

/// Reimport affected models and refresh their dependency graph. A failure leaves
/// both the scene and registry unchanged. Source files and caches are never written.
pub fn reimport_changed_models(
    root: &Path,
    registry: &mut AssetRegistry,
    scene: &mut Scene,
    changed: impl IntoIterator<Item = AssetId>,
) -> Result<Vec<ModelReimport>, String> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let plans = plan_with_root(Some(&root), registry, scene, changed)?;
    let mut next_registry = registry.clone();
    let mut next_scene = scene.clone();
    let mut results = Vec::new();
    let mut seen = BTreeSet::new();
    for plan in plans {
        if !seen.insert(plan.registry_id) {
            return Err("Duplicate scene model source".into());
        }
        let path = root.join(&plan.path);
        let resolved = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", plan.path))?;
        if !resolved.starts_with(&root) || !resolved.is_file() {
            return Err(format!("{}: model leaves the project folder", plan.path));
        }
        let (asset, fingerprint) =
            import_model_snapshot(&path).map_err(|e| format!("{}: {e}", plan.path))?;
        next_registry
            .index_model(&root, &plan.path)
            .map_err(|e| format!("{}: {e}", plan.path))?;
        if model_fingerprint(&path).map_err(|e| format!("{}: {e}", plan.path))? != fingerprint {
            return Err(format!("{}: source changed during reimport", plan.path));
        }
        let new_mesh = asset.id;
        if new_mesh != plan.old_mesh {
            let original_path = next_scene
                .asset_sources
                .iter()
                .find(|s| s.id == plan.scene_source)
                .ok_or("Missing scene source")?
                .path
                .clone();
            next_scene
                .reimport_source(plan.scene_source, asset, original_path)
                .map_err(|e| format!("{}: {e}", plan.path))?;
        }
        results.push(ModelReimport {
            plan,
            new_mesh,
            fingerprint,
        });
    }
    *registry = next_registry;
    *scene = next_scene;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};

    #[test]
    fn project_plans_legacy_absolute_links_without_rewriting_them() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-absolute-link-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("model.obj");
        std::fs::write(&path, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let mut registry = AssetRegistry::default();
        let id = registry.index_model(&root, "model.obj").unwrap().source;
        let (asset, _) = import_model_snapshot(&path).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset).unwrap();
        let original = path.canonicalize().unwrap().to_str().unwrap().to_owned();
        scene.register_source(mesh, original.clone()).unwrap();
        assert!(plan_model_reimports(&registry, &scene, [id])
            .unwrap()
            .is_empty());
        assert_eq!(
            plan_model_reimports_in_project(&root, &registry, &scene, [id])
                .unwrap()
                .len(),
            1
        );
        std::fs::write(&path, "v 0 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let results = reimport_changed_models(&root, &mut registry, &mut scene, [id]).unwrap();
        assert_ne!(results[0].plan.old_mesh, results[0].new_mesh);
        assert_eq!(scene.asset_sources[0].path, original);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            plan_model_reimports_in_project(&root, &registry, &scene, [id])
                .unwrap()
                .len(),
            1
        );
        assert!(reimport_changed_models(&root, &mut registry, &mut scene, [id]).is_err());
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn dependency_reimports_are_atomic_and_refresh_scene_references() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-reimport-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("shared.mtl"), "newmtl Paint\nKd 1 0 0\n").unwrap();
        let mut registry = AssetRegistry::default();
        let mut scene = Scene::default();
        for (id, name, size) in [(1, "a.obj", 1), (2, "b.obj", 2)] {
            let text = format!(
                "mtllib shared.mtl\nv 0 0 0\nv {size} 0 0\nv 0 1 0\nusemtl Paint\nf 1 2 3\n"
            );
            std::fs::write(root.join(name), text).unwrap();
            registry.index_model(&root, name).unwrap();
            let (asset, _) = import_model_snapshot(&root.join(name)).unwrap();
            let mesh = scene.add_asset(asset).unwrap();
            scene.register_source(mesh, name.into()).unwrap();
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: name.into(),
                transform: Transform::default(),
            });
        }
        let dependency = registry.find("shared.mtl").unwrap().unwrap();
        assert_eq!(
            plan_model_reimports(&registry, &scene, [dependency])
                .unwrap()
                .len(),
            2
        );
        let before = scene.clone();
        let registry_before = registry.clone();
        let original_b = std::fs::read(root.join("b.obj")).unwrap();
        std::fs::write(root.join("shared.mtl"), "newmtl Paint\nKd 0 1 0\n").unwrap();
        std::fs::write(root.join("b.obj"), "invalid").unwrap();
        assert!(reimport_changed_models(&root, &mut registry, &mut scene, [dependency]).is_err());
        assert_eq!(scene, before);
        assert_eq!(registry, registry_before);
        std::fs::write(root.join("b.obj"), original_b).unwrap();
        let results =
            reimport_changed_models(&root, &mut registry, &mut scene, [dependency]).unwrap();
        assert_eq!(results.len(), 2);
        for (object, result) in scene.objects.iter().zip(results) {
            assert_ne!(result.plan.old_mesh, result.new_mesh);
            assert_eq!(object.mesh, Some(result.new_mesh));
        }
        let a = registry.find("a.obj").unwrap().unwrap();
        std::fs::write(root.join("new.mtl"), "newmtl Paint\nKd 0 0 1\n").unwrap();
        std::fs::write(
            root.join("a.obj"),
            "mtllib new.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Paint\nf 1 2 3\n",
        )
        .unwrap();
        assert_eq!(
            reimport_changed_models(&root, &mut registry, &mut scene, [a])
                .unwrap()
                .len(),
            1
        );
        let new_dependency = registry.find("new.mtl").unwrap().unwrap();
        assert!(registry.affected_by(new_dependency).unwrap().contains(&a));
        assert!(!registry.affected_by(dependency).unwrap().contains(&a));
        let unchanged = reimport_changed_models(&root, &mut registry, &mut scene, [a]).unwrap();
        assert_eq!(unchanged[0].plan.old_mesh, unchanged[0].new_mesh);
        std::fs::remove_dir_all(root).unwrap();
    }
}
