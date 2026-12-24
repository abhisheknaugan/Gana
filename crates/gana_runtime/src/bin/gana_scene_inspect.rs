//! Inspect the serialized size of a saved scene without changing it.
use gana_core::scene_io;
use std::io::Read;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("Usage: gana_scene_inspect SCENE")?;
    if args.next().is_some() {
        return Err("Usage: gana_scene_inspect SCENE".into());
    }
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    let scene = scene_io::decode(&text)?;
    let meshes = scene_io::embedded_mesh_sizes(&scene)?;
    let terrains = scene_io::embedded_terrain_sizes(&scene)?;
    let usage = scene.mesh_usage()?;
    // Older scene versions can differ from the current encoder.
    let canonical = scene_io::encode(&scene)?;
    let mesh_bytes: usize = meshes.iter().map(|record| record.bytes).sum();
    let terrain_bytes: usize = terrains.iter().map(|record| record.bytes).sum();
    let other_bytes = canonical
        .len()
        .checked_sub(mesh_bytes + terrain_bytes)
        .ok_or("Scene record sizes exceed file size")?;
    println!("Input bytes: {}", text.len());
    println!(
        "Current encoding bytes: {} / {}",
        canonical.len(),
        scene_io::MAX_SCENE_BYTES
    );
    println!("Embedded mesh bytes: {mesh_bytes}");
    println!("Terrain record bytes: {terrain_bytes}");
    println!("Other bytes: {other_bytes}");
    for terrain in terrains {
        println!(
            "Terrain mesh {}: {}x{}, {} record bytes",
            terrain.mesh, terrain.width, terrain.depth, terrain.bytes
        );
    }
    for mesh in meshes {
        println!("Mesh {} {:?}: {} bytes", mesh.id, mesh.name, mesh.bytes);
    }
    for entry in usage.iter().filter(|entry| !entry.is_scene_referenced()) {
        println!(
            "Scene-unreferenced mesh {} (source registered: {})",
            entry.mesh, entry.source
        );
    }
    println!("External documents such as HLOD are not included in reference checks.");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana scene inspection: {error}");
        std::process::exit(1);
    }
}
