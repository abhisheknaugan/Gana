//! Pack, validate, inspect, update or unpack a scene bundle.
use gana_core::scene_io;
use std::{
    io::{Read, Write},
    path::Path,
};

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

fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(path);
        return Err(error.to_string());
    }
    Ok(())
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_scene_bundle pack SCENE_OR_BUNDLE NEW_DIRECTORY | check DIRECTORY | inventory DIRECTORY | update SCENE_OR_BUNDLE EXISTING_DIRECTORY | unpack DIRECTORY NEW_SCENE";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, input, output] if command == "pack" => {
            let scene = read_scene(Path::new(input))?;
            scene_io::save_bundle(Path::new(output), &scene)?;
            println!("Packed {} terrain documents", scene.terrains.len());
        }
        [command, input] if command == "check" => {
            let scene = scene_io::load_bundle(Path::new(input))?;
            println!(
                "Bundle valid: {} objects, {} terrains",
                scene.objects.len(),
                scene.terrains.len()
            );
        }
        [command, input] if command == "inventory" => {
            let inventory = scene_io::bundle_inventory(Path::new(input))?;
            println!("Manifest: {} bytes", inventory.manifest_bytes);
            println!(
                "Referenced terrain: {} documents, {} bytes",
                inventory.referenced_documents, inventory.referenced_bytes
            );
            println!(
                "Retained terrain: {} documents, {} bytes",
                inventory.retained_documents, inventory.retained_bytes
            );
            println!("Other entries: {}", inventory.other_entries);
        }
        [command, input, output] if command == "update" => {
            let scene = read_scene(Path::new(input))?;
            scene_io::update_bundle(Path::new(output), &scene)?;
            println!(
                "Updated bundle with {} terrain documents",
                scene.terrains.len()
            );
        }
        [command, input, output] if command == "unpack" => {
            let scene = scene_io::load_bundle(Path::new(input))?;
            let text = scene_io::encode(&scene)?;
            write_new(Path::new(output), &text)?;
            println!("Unpacked {} bytes", text.len());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana scene bundle: {error}");
        std::process::exit(1);
    }
}
