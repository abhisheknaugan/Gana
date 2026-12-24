//! Export a scene or scene bundle to a new streamed world directory.
use gana_core::scene_io;
use gana_runtime::WorldBundle;
use std::{io::Read, path::Path};

fn read_scene(path: &Path) -> Result<gana_core::Scene, String> {
    if path.is_dir() {
        return scene_io::load_bundle(path);
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    scene_io::decode(&text)
}

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_world_export SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE [--terrain-bundles]";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (input, output, size, terrain_bundles) = match args.as_slice() {
        [input, output, size] => (input, output, size, false),
        [input, output, size, flag] if flag == "--terrain-bundles" => (input, output, size, true),
        _ => return Err(USAGE.into()),
    };
    let size: f64 = size.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
    let scene = read_scene(Path::new(input))?;
    let bundle = if terrain_bundles {
        WorldBundle::export_new_with_terrain_bundles(Path::new(output), &scene, size)?
    } else {
        WorldBundle::export_new(Path::new(output), &scene, size)?
    };
    println!("Exported {} world cells", bundle.catalog.cells().count());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana world export: {error}");
        std::process::exit(1);
    }
}
