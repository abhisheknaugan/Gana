//! Export adjoining terrain objects from a scene as a binary PGM.
use gana_core::{scene_io, Scene};
use std::{
    io::{Read, Write},
    path::Path,
};

fn read_scene(path: &Path) -> Result<Scene, String> {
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
        "Usage: gana_terrain_join SCENE_OR_BUNDLE NEW_OUTPUT.pgm OBJECT_ID [OBJECT_ID ...]";
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if !Path::new(&output)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pgm"))
    {
        return Err(USAGE.into());
    }
    let ids = args
        .map(|arg| {
            arg.to_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|id| *id != 0)
                .ok_or(USAGE)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() || ids.len() > 256 {
        return Err(USAGE.into());
    }
    let scene = read_scene(Path::new(&input))?;
    let bytes = scene.encode_tiled_heightmap_pgm(&ids)?;
    let path = Path::new(&output);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let result = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(path);
        return Err(error.to_string());
    }
    println!(
        "Exported {} terrain objects, {} bytes",
        ids.len(),
        bytes.len()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana terrain join: {error}");
        std::process::exit(1);
    }
}
