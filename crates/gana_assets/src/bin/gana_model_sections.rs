//! Convert a static glTF into a scene bundle of mesh sections.
use gana_core::{scene_io, Scene, SceneObject, Transform};
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_model_sections INPUT.gltf|INPUT.glb NEW_BUNDLE_DIRECTORY";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let sections = gana_assets::import_gltf_sections(Path::new(&input))?;
    let mut scene = Scene::default();
    let count = sections.len();
    for (index, asset) in sections.into_iter().enumerate() {
        let name = asset.name.clone();
        let mesh = scene.add_asset(asset)?;
        scene.objects.push(SceneObject {
            id: index as u64 + 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name,
            transform: Transform::default(),
        });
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
