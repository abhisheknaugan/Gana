//! Apply dependency-triggered model imports as one in-memory transaction.
use crate::{
    import_model_sections_snapshot, import_model_snapshot, model_fingerprint, AssetId,
    AssetRegistry,
};
use gana_core::{Scene, SourceSection};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelReimportPlan {
    pub registry_id: AssetId,
    pub scene_source: u64,
    /// Portable project-relative registry path used to read the model.
    pub path: String,
    pub old_mesh: u64,
    pub section: Option<SourceSection>,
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
            plans.push(ModelReimportPlan {
                registry_id: id,
                scene_source: source.id,
                path: path.to_owned(),
                old_mesh: source.mesh,
                section: source.section,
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
    let mut grouped: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for plan in &plans {
        grouped.entry(plan.registry_id).or_default().push(plan);
    }
    for plan in &plans {
        let Some(members) = grouped.remove(&plan.registry_id) else {
            continue;
        };
        let path = root.join(&plan.path);
        let resolved = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", plan.path))?;
        if !resolved.starts_with(&root) || !resolved.is_file() {
            return Err(format!("{}: model leaves the project folder", plan.path));
        }
        let (assets, fingerprint) = if plan.section.is_some() {
            import_model_sections_snapshot(&path)
        } else {
            import_model_snapshot(&path).map(|(asset, stamp)| (vec![asset], stamp))
        }
        .map_err(|e| format!("{}: {e}", plan.path))?;
        if members
            .iter()
            .any(|p| p.section.is_some() != plan.section.is_some())
        {
            return Err("Conflicting model source types".into());
        }
        let original_path = next_scene
            .asset_sources
            .iter()
            .find(|s| s.id == plan.scene_source)
            .ok_or("Missing scene source")?
            .path
            .clone();
        let new_meshes: Vec<_> = if plan.section.is_some() {
            let ids: Vec<_> = assets.iter().map(|a| a.id).collect();
            if members.iter().any(|p| {
                next_scene
                    .asset_sources
                    .iter()
                    .find(|s| s.id == p.scene_source)
                    .is_none_or(|s| s.path != original_path)
            }) {
                return Err("Conflicting section source paths".into());
            }
            next_scene
                .reimport_source_sections(plan.scene_source, assets, original_path)
                .map_err(|e| format!("{}: {e}", plan.path))?;
            ids
        } else {
            if members.len() != 1 {
                return Err("Duplicate scene model source".into());
            }
            let asset = assets.into_iter().next().ok_or("Missing imported mesh")?;
            let id = asset.id;
            if id != plan.old_mesh {
                next_scene
                    .reimport_source(plan.scene_source, asset, original_path)
                    .map_err(|e| format!("{}: {e}", plan.path))?;
            }
            vec![id]
        };
        next_registry
            .index_model(&root, &plan.path)
            .map_err(|e| format!("{}: {e}", plan.path))?;
        if model_fingerprint(&path).map_err(|e| format!("{}: {e}", plan.path))? != fingerprint {
            return Err(format!("{}: source changed during reimport", plan.path));
        }
        for member in members {
            let index = member.section.map_or(0, |s| s.index as usize);
            let new_mesh = *new_meshes.get(index).ok_or("Missing imported section")?;
            results.push(ModelReimport {
                plan: member.clone(),
                new_mesh,
                fingerprint: fingerprint.clone(),
            });
        }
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
    fn obj_sections_reimport_when_material_dependency_changes() {
        let root =
            std::env::temp_dir().join(format!("gana-obj-section-reimport-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("model.obj"),
            "mtllib paint.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl Paint\nf 1 2 3\n",
        )
        .unwrap();
        std::fs::write(root.join("paint.mtl"), "newmtl Paint\nKd 1 0 0\n").unwrap();
        let mut registry = AssetRegistry::default();
        registry.index_model(&root, "model.obj").unwrap();
        let dependency = registry.find("paint.mtl").unwrap().unwrap();
        let (sections, _) = import_model_sections_snapshot(&root.join("model.obj")).unwrap();
        assert_eq!(sections.len(), 1);
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(sections.into_iter().next().unwrap())
            .unwrap();
        scene
            .register_source_part(
                mesh,
                "model.obj".into(),
                Some(SourceSection { index: 0, count: 1 }),
            )
            .unwrap();
        std::fs::write(root.join("paint.mtl"), "newmtl Paint\nKd 0 1 0\n").unwrap();
        let results =
            reimport_changed_models(&root, &mut registry, &mut scene, [dependency]).unwrap();
        assert_ne!(results[0].new_mesh, mesh);
        assert_eq!(scene.asset_sources[0].mesh, results[0].new_mesh);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sectioned_dependency_reimport_is_grouped_and_atomic() {
        let root =
            std::env::temp_dir().join(format!("gana-section-reimport-{}", std::process::id()));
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
        let mut registry = AssetRegistry::default();
        registry.index_model(&root, "model.gltf").unwrap();
        let dependency = registry.find("geometry.bin").unwrap().unwrap();
        let sections = crate::import_gltf_sections(&root.join("model.gltf")).unwrap();
        assert_eq!(sections.len(), 2);
        let mut scene = Scene::default();
        for (index, asset) in sections.into_iter().enumerate() {
            let mesh = scene.add_asset(asset).unwrap();
            scene
                .register_source_part(
                    mesh,
                    "model.gltf".into(),
                    Some(SourceSection {
                        index: index as u32,
                        count: 2,
                    }),
                )
                .unwrap();
            scene.objects.push(SceneObject {
                id: index as u64 + 1,
                parent: None,
                mesh: Some(mesh),
                name: "part".into(),
                material: None,
                transform: Transform::default(),
            });
        }
        let original = scene.clone();
        std::fs::write(root.join("geometry.bin"), geometry(2.)).unwrap();
        let results =
            reimport_changed_models(&root, &mut registry, &mut scene, [dependency]).unwrap();
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|r| r.new_mesh != r.plan.old_mesh));
        assert_eq!(results[0].fingerprint, results[1].fingerprint);
        assert_ne!(scene.objects[0].mesh, original.objects[0].mesh);
        let before = scene.clone();
        let old_registry = registry.clone();
        std::fs::write(
            root.join("model.gltf"),
            model.replace(r#",{"attributes":{"POSITION":1}}"#, ""),
        )
        .unwrap();
        assert!(reimport_changed_models(&root, &mut registry, &mut scene, [dependency]).is_err());
        assert_eq!(scene, before);
        assert_eq!(registry, old_registry);
        std::fs::remove_dir_all(root).unwrap();
    }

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
