//! Export a streamed world with its virtual texture products.
use gana_core::scene_io;
use gana_runtime::WorldBundle;
use std::{io::Read, path::Path};

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_world_export_portable SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE [--asset-root DIRECTORY]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    let size = args.next().ok_or(USAGE)?;
    let size: f64 = size.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
    let extra = match args.next() {
        None => None,
        Some(flag) if flag == "--asset-root" => Some(args.next().ok_or(USAGE)?),
        _ => return Err(USAGE.into()),
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let input = Path::new(&input);
    let (scene, root) = if input.is_dir() {
        (scene_io::load_bundle(input)?, input)
    } else {
        let file = std::fs::File::open(input).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let root = input
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        (scene_io::decode(&text)?, root)
    };
    let mut roots = Vec::new();
    if let Some(extra) = &extra {
        roots.push(Path::new(extra));
    }
    roots.push(root);
    gana_assets::export_world_with_virtual_textures(
        Path::new(&output),
        &scene,
        &roots,
        |staging| WorldBundle::export_new_with_asset_bundles(staging, &scene, size).map(|_| ()),
    )?;
    println!(
        "Exported portable world to {}",
        Path::new(&output).display()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana world export: {error}");
        std::process::exit(1);
    }
}
