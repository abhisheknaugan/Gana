//! Extract one embedded terrain into a standalone document without changing the scene.
use gana_core::{scene_io, TerrainAsset};
use std::io::{Read, Write};

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_terrain_extract SCENE_OR_BUNDLE MESH_ID OUTPUT";
    let mut args = std::env::args_os().skip(1);
    let scene_path = args.next().ok_or(USAGE)?;
    let id = args
        .next()
        .ok_or(USAGE)?
        .to_str()
        .ok_or(USAGE)?
        .parse::<u64>()
        .map_err(|_| USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let path = std::path::Path::new(&scene_path);
    let terrain: TerrainAsset = if path.is_dir() {
        scene_io::BundleTerrainReader::open(path)?.load(id)?
    } else {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        scene_io::decode(&text)?
            .terrains
            .into_iter()
            .find(|terrain| terrain.mesh == id)
            .ok_or("Terrain mesh not found")?
    };
    let document = terrain.encode_document()?;
    // Never overwrite a scene or an existing document.
    let path = std::path::Path::new(&output);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let result = file
        .write_all(document.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(path);
        return Err(error.to_string());
    }
    println!("Extracted terrain {id}: {} bytes", document.len());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana terrain extraction: {error}");
        std::process::exit(1);
    }
}
