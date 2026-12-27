//! Convert a static model into a scene bundle of mesh sections.
use gana_core::{scene_io, MeshAsset, Scene, SceneObject, SourceSection, Transform};
use std::collections::HashSet;
use std::path::Path;

fn section_scene(sections: Vec<MeshAsset>, source: String) -> Result<Scene, String> {
    let mut scene = Scene::default();
    let count = sections.len();
    if count == 0 || count > 100_000 {
        return Err("Invalid mesh section count".into());
    }
    // Identical meshes share a content ID, so their instances cannot be
    // independently remapped if the source sections later diverge.
    let linked = sections.iter().map(|a| a.id).collect::<HashSet<_>>().len() == count;
    for (index, asset) in sections.into_iter().enumerate() {
        let name = asset.name.clone();
        let mesh = scene.add_asset(asset)?;
        if linked {
            scene.register_source_part(
                mesh,
                source.clone(),
                Some(SourceSection {
                    index: index as u32,
                    count: count as u32,
                }),
            )?;
        }
        scene.objects.push(SceneObject {
            id: index as u64 + 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name,
            transform: Transform::default(),
        });
    }
    Ok(scene)
}

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_model_sections INPUT.gltf|INPUT.glb|INPUT.obj NEW_BUNDLE_DIRECTORY";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let input = Path::new(&input)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let source = input
        .to_str()
        .ok_or("Source path must be valid Unicode")?
        .to_owned();
    let (sections, _) = gana_assets::import_model_sections_snapshot(&input)?;
    let count = sections.len();
    let scene = section_scene(sections, source)?;
    if scene.asset_sources.is_empty() {
        eprintln!("Identical sections share mesh IDs. Bundle will contain baked sections without source links.");
    }
    scene_io::save_bundle(Path::new(&output), &scene)?;
    println!(
        "Wrote {count} mesh sections to {}",
        Path::new(&output).display()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_scene_retains_section_links() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/pyramid.gltf")
            .canonicalize()
            .unwrap();
        let sections = gana_assets::import_gltf_sections(&path).unwrap();
        let count = sections.len();
        let scene = section_scene(sections, path.to_str().unwrap().into()).unwrap();
        let restored = scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();
        assert_eq!(restored.asset_sources.len(), count);
        assert!(restored.asset_sources.iter().all(|s| s.section.is_some()));
    }

    #[test]
    fn duplicate_sections_remain_placeable_as_baked_instances() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
        let asset = gana_assets::import_gltf_sections(&path).unwrap().remove(0);
        let scene = section_scene(vec![asset.clone(), asset], "model.gltf".into()).unwrap();
        assert_eq!(scene.objects.len(), 2);
        assert_eq!(scene.objects[0].mesh, scene.objects[1].mesh);
        assert!(scene.asset_sources.is_empty());
    }
}
