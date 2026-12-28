//! Export a scene or scene bundle to a new streamed world directory.
use gana_core::scene_io;
use gana_runtime::WorldBundle;
use json::JsonValue;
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

fn plan(
    input: &Path,
    size: f64,
    terrain_bundles: bool,
    asset_bundles: bool,
    json_output: bool,
    max_cell_bytes: Option<usize>,
) -> Result<(), String> {
    let scene = read_scene(input)?;
    let plan = if asset_bundles {
        WorldBundle::plan_asset_bundle_export(&scene, size)?
    } else {
        WorldBundle::plan_export(&scene, size, terrain_bundles)?
    };
    if json_output {
        let mut cells = JsonValue::new_array();
        for cell in &plan.cells {
            let mut item = json::object! { x: cell.cell.x, z: cell.cell.z, bundled: cell.bundled, objects: cell.objects };
            match &cell.bytes {
                Ok(bytes) => {
                    item["bytes"] = (*bytes).into();
                    if let Some(limit) = max_cell_bytes {
                        item["within_budget"] = (*bytes <= limit).into();
                    }
                }
                Err(error) => item["error"] = error.as_str().into(),
            }
            cells.push(item).map_err(|e| e.to_string())?;
        }
        let mut report = json::object! { version: 1, global_bytes: plan.global_bytes, catalog_bytes: plan.catalog_bytes, graph_index_bytes: plan.graph_index_bytes };
        if let Some(total) = plan.total_bytes() {
            report["total_bytes"] = total.into();
        }
        if let Some(limit) = max_cell_bytes {
            report["max_cell_bytes"] = limit.into();
        }
        report["cells"] = cells;
        println!("{}", report.dump());
    } else {
        println!(
            "Global: {} bytes, catalog: {} bytes, graph index: {} bytes",
            plan.global_bytes, plan.catalog_bytes, plan.graph_index_bytes
        );
        for cell in &plan.cells {
            match &cell.bytes {
                Ok(bytes) => {
                    let exceeded = max_cell_bytes.is_some_and(|limit| *bytes > limit);
                    println!(
                        "Cell ({}, {}): {bytes} bytes, bundled: {}, over budget: {exceeded}",
                        cell.cell.x, cell.cell.z, cell.bundled
                    );
                }
                Err(error) => println!("Cell ({}, {}): {error}", cell.cell.x, cell.cell.z),
            }
        }
        if let Some(total) = plan.total_bytes() {
            println!("Total: {total} bytes");
        }
    }
    if plan.total_bytes().is_none() {
        return Err("One or more cells cannot be encoded".into());
    }
    if max_cell_bytes.is_some_and(|limit| {
        plan.cells
            .iter()
            .any(|cell| cell.bytes.as_ref().is_ok_and(|bytes| *bytes > limit))
    }) {
        return Err("One or more cells exceed the requested byte budget".into());
    }
    Ok(())
}

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_world_export SCENE_OR_BUNDLE NEW_DIRECTORY CELL_SIZE [--terrain-bundles|--asset-bundles] [--max-cell-bytes N] | plan SCENE_OR_BUNDLE CELL_SIZE [--terrain-bundles|--asset-bundles] [--json] [--max-cell-bytes N]";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "plan") {
        if args.len() < 3 {
            return Err(USAGE.into());
        }
        let size = args[2].to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
        let (mut bundles, mut asset_bundles, mut json_output) = (false, false, false);
        let mut max_cell_bytes = None;
        let mut flags = args[3..].iter();
        while let Some(flag) = flags.next() {
            if flag == "--terrain-bundles" && !bundles && !asset_bundles {
                bundles = true;
            } else if flag == "--asset-bundles" && !bundles && !asset_bundles {
                asset_bundles = true;
            } else if flag == "--json" && !json_output {
                json_output = true;
            } else if flag == "--max-cell-bytes" && max_cell_bytes.is_none() {
                let value = flags
                    .next()
                    .and_then(|v| v.to_str())
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|v| *v > 0)
                    .ok_or(USAGE)?;
                max_cell_bytes = Some(value);
            } else {
                return Err(USAGE.into());
            }
        }
        return plan(
            Path::new(&args[1]),
            size,
            bundles,
            asset_bundles,
            json_output,
            max_cell_bytes,
        );
    }
    if args.len() < 3 {
        return Err(USAGE.into());
    }
    let (input, output, size) = (&args[0], &args[1], &args[2]);
    let (mut terrain_bundles, mut asset_bundles, mut max_cell_bytes) = (false, false, None);
    let mut flags = args[3..].iter();
    while let Some(flag) = flags.next() {
        if flag == "--terrain-bundles" && !terrain_bundles && !asset_bundles {
            terrain_bundles = true;
        } else if flag == "--asset-bundles" && !terrain_bundles && !asset_bundles {
            asset_bundles = true;
        } else if flag == "--max-cell-bytes" && max_cell_bytes.is_none() {
            max_cell_bytes = Some(
                flags
                    .next()
                    .and_then(|v| v.to_str())
                    .and_then(|v| v.parse::<usize>().ok())
                    .filter(|v| *v > 0)
                    .ok_or(USAGE)?,
            );
        } else {
            return Err(USAGE.into());
        }
    }
    let size: f64 = size.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?;
    let scene = read_scene(Path::new(input))?;
    if !scene.virtual_texture_bindings.is_empty() {
        return Err(
            "Use gana_world_export_portable from gana_player to include virtual texture products"
                .into(),
        );
    }
    if let Some(limit) = max_cell_bytes {
        let plan = if asset_bundles {
            WorldBundle::plan_asset_bundle_export(&scene, size)?
        } else {
            WorldBundle::plan_export(&scene, size, terrain_bundles)?
        };
        plan.check_cell_budget(limit)?;
    }
    let bundle = if asset_bundles {
        WorldBundle::export_new_with_asset_bundles(Path::new(output), &scene, size)?
    } else if terrain_bundles {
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
