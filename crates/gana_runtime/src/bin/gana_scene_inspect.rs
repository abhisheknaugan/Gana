//! Inspect the serialized size of a saved scene without changing it.
use gana_core::scene_io;
use json::JsonValue;
use std::io::Read;

fn json_report(
    inline_encoding: &Result<usize, String>,
    inline_budget: Option<usize>,
    input_bytes: u64,
    bundled: bool,
    meshes: &[scene_io::EmbeddedMeshSize],
    terrains: &[scene_io::EmbeddedTerrainSize],
    unreferenced: &std::collections::HashMap<u64, bool>,
) -> Result<JsonValue, String> {
    let mut report = json::object! {
        version: 1, bundled: bundled, input_bytes: input_bytes,
        inline_limit_bytes: scene_io::MAX_SCENE_BYTES,
        mesh_bytes: meshes.iter().map(|m| m.bytes).sum::<usize>(),
        texture_bytes: meshes.iter().map(|m| m.texture_bytes).sum::<usize>(),
        terrain_bytes: terrains.iter().map(|t| t.bytes).sum::<usize>(),
        unreferenced_mesh_bytes: meshes.iter().filter(|m| unreferenced.contains_key(&m.id)).map(|m| m.bytes).sum::<usize>()
    };
    match inline_encoding {
        Ok(bytes) => {
            report["inline_bytes"] = (*bytes).into();
            report["inline_headroom_bytes"] = (scene_io::MAX_SCENE_BYTES - bytes).into();
        }
        Err(error) => report["inline_encoding_error"] = error.as_str().into(),
    }
    if let Some(budget) = inline_budget {
        report["inline_budget_bytes"] = budget.into();
        report["inline_budget_passed"] = inline_encoding
            .as_ref()
            .is_ok_and(|bytes| *bytes <= budget)
            .into();
    }
    let mut terrain_list = JsonValue::new_array();
    for terrain in terrains {
        terrain_list
            .push(json::object! {
                mesh: terrain.mesh.to_string(), width: terrain.width, depth: terrain.depth,
                bytes: terrain.bytes, height_bytes: terrain.height_bytes,
                paint_bytes: terrain.paint_bytes, layer_bytes: terrain.layer_bytes
            })
            .map_err(|e| e.to_string())?;
    }
    report["terrains"] = terrain_list;
    Ok(report)
}

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    const USAGE: &str =
        "Usage: gana_scene_inspect SCENE_OR_BUNDLE [--top N] [--unreferenced-only] [--json] [--max-inline-bytes N]";
    let path = args.next().ok_or(USAGE)?;
    let mut top = None;
    let mut unreferenced_only = false;
    let mut json_output = false;
    let mut inline_budget = None;
    while let Some(arg) = args.next() {
        if arg == "--top" && top.is_none() {
            let value = args.next().ok_or(USAGE)?;
            let count: usize = value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            if count == 0 {
                return Err(USAGE.into());
            }
            top = Some(count);
        } else if arg == "--max-inline-bytes" && inline_budget.is_none() {
            let value = args.next().ok_or(USAGE)?;
            let budget: usize = value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
            if budget == 0 {
                return Err(USAGE.into());
            }
            inline_budget = Some(budget);
        } else if arg == "--unreferenced-only" && !unreferenced_only {
            unreferenced_only = true;
        } else if arg == "--json" && !json_output {
            json_output = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let path = std::path::Path::new(&path);
    let bundled = path.is_dir();
    let (scene, input_bytes) = if bundled {
        (
            scene_io::load_bundle(path)?,
            scene_io::bundle_serialized_size(path)?,
        )
    } else {
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let mut text = String::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        let scene = scene_io::decode(&text)?;
        (scene, text.len() as u64)
    };
    let mut meshes = scene_io::embedded_mesh_sizes(&scene)?;
    let terrains = scene_io::embedded_terrain_sizes(&scene)?;
    let usage = scene.mesh_usage()?;
    let inline_encoding = scene_io::encode(&scene).map(|text| text.len());
    let budget_failed = inline_budget
        .is_some_and(|budget| !inline_encoding.as_ref().is_ok_and(|bytes| *bytes <= budget));
    let unreferenced: std::collections::HashMap<_, _> = usage
        .iter()
        .filter(|entry| !entry.is_scene_referenced())
        .map(|entry| (entry.mesh, entry.source))
        .collect();
    if json_output {
        let mut report = json_report(
            &inline_encoding,
            inline_budget,
            input_bytes,
            bundled,
            &meshes,
            &terrains,
            &unreferenced,
        )?;
        meshes.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then(a.id.cmp(&b.id)));
        let mut selected = JsonValue::new_array();
        for mesh in meshes
            .iter()
            .filter(|m| !unreferenced_only || unreferenced.contains_key(&m.id))
            .take(top.unwrap_or(usize::MAX))
        {
            selected.push(json::object! {
                id: mesh.id.to_string(), name: mesh.name.as_str(), bytes: mesh.bytes,
                texture_bytes: mesh.texture_bytes, scene_unreferenced: unreferenced.contains_key(&mesh.id)
            }).map_err(|e| e.to_string())?;
        }
        report["meshes"] = selected;
        println!("{}", report.dump());
        if budget_failed {
            return Err("Inline scene budget exceeded or encoding unavailable".into());
        }
        return Ok(());
    }
    let mesh_bytes: usize = meshes.iter().map(|record| record.bytes).sum();
    let terrain_bytes: usize = terrains.iter().map(|record| record.bytes).sum();
    println!("Input bytes: {input_bytes}");
    // A readable older file can exceed the cap when encoded in the current format.
    match inline_encoding {
        Ok(bytes) => {
            println!(
                "Current encoding bytes: {} / {}",
                bytes,
                scene_io::MAX_SCENE_BYTES
            );
            let change = bytes as i64 - input_bytes as i64;
            println!("Resave change bytes: {change:+}");
            println!("Save headroom bytes: {}", scene_io::MAX_SCENE_BYTES - bytes);
            let other_bytes = bytes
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
    if let Some(budget) = inline_budget {
        println!(
            "Inline budget {budget} bytes: {}",
            if budget_failed { "failed" } else { "passed" }
        );
    }
    if budget_failed {
        return Err("Inline scene budget exceeded or encoding unavailable".into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana scene inspection: {error}");
        std::process::exit(1);
    }
}
