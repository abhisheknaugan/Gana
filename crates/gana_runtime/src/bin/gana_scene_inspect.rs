//! Inspect the serialized size of a saved scene without changing it.
use gana_core::scene_io;
use std::io::Read;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    const USAGE: &str = "Usage: gana_scene_inspect SCENE [--top N] [--unreferenced-only]";
    let path = args.next().ok_or(USAGE)?;
    let mut top = None;
    let mut unreferenced_only = false;
    while let Some(arg) = args.next() {
        if arg == "--top" && top.is_none() {
            let value = args.next().ok_or(USAGE)?;
            let count: usize = value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            if count == 0 {
                return Err(USAGE.into());
            }
            top = Some(count);
        } else if arg == "--unreferenced-only" && !unreferenced_only {
            unreferenced_only = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    let scene = scene_io::decode(&text)?;
    let mut meshes = scene_io::embedded_mesh_sizes(&scene)?;
    let terrains = scene_io::embedded_terrain_sizes(&scene)?;
    let usage = scene.mesh_usage()?;
    let mesh_bytes: usize = meshes.iter().map(|record| record.bytes).sum();
    let terrain_bytes: usize = terrains.iter().map(|record| record.bytes).sum();
    println!("Input bytes: {}", text.len());
    // A readable older file can exceed the cap when encoded in the current format.
    match scene_io::encode(&scene) {
        Ok(canonical) => {
            println!(
                "Current encoding bytes: {} / {}",
                canonical.len(),
                scene_io::MAX_SCENE_BYTES
            );
            let change = canonical.len() as i64 - text.len() as i64;
            println!("Resave change bytes: {change:+}");
            println!(
                "Save headroom bytes: {}",
                scene_io::MAX_SCENE_BYTES - canonical.len()
            );
            let other_bytes = canonical
                .len()
                .checked_sub(mesh_bytes + terrain_bytes)
                .ok_or("Scene record sizes exceed file size")?;
            println!("Other bytes: {other_bytes}");
        }
        Err(error) => println!("Current encoding unavailable: {error}"),
    }
    println!("Embedded mesh bytes: {mesh_bytes}");
    let texture_bytes: usize = meshes.iter().map(|mesh| mesh.texture_bytes).sum();
    println!("Mesh texture record bytes: {texture_bytes}");
    println!("Terrain record bytes: {terrain_bytes}");
    println!(
        "Terrain layer and tiling bytes: {}",
        terrains.iter().map(|t| t.layer_bytes).sum::<usize>()
    );
    let unreferenced: std::collections::HashMap<_, _> = usage
        .iter()
        .filter(|entry| !entry.is_scene_referenced())
        .map(|entry| (entry.mesh, entry.source))
        .collect();
    let unreferenced_bytes: usize = meshes
        .iter()
        .filter(|mesh| unreferenced.contains_key(&mesh.id))
        .map(|mesh| mesh.bytes)
        .sum();
    println!("Scene-unreferenced mesh bytes: {unreferenced_bytes}");
    for terrain in terrains {
        println!(
            "Terrain mesh {}: {}x{}, {} record bytes ({} height, {} paint, {} layers and tiling)",
            terrain.mesh,
            terrain.width,
            terrain.depth,
            terrain.bytes,
            terrain.height_bytes,
            terrain.paint_bytes,
            terrain.layer_bytes
        );
    }
    if unreferenced_only {
        meshes.retain(|mesh| unreferenced.contains_key(&mesh.id));
    }
    meshes.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.id.cmp(&b.id)));
    for mesh in meshes.into_iter().take(top.unwrap_or(usize::MAX)) {
        println!(
            "Mesh {} {:?}: {} bytes ({} texture bytes)",
            mesh.id, mesh.name, mesh.bytes, mesh.texture_bytes
        );
        if let Some(source) = unreferenced.get(&mesh.id) {
            println!(
                "Scene-unreferenced mesh {} (source registered: {source})",
                mesh.id
            );
        }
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
