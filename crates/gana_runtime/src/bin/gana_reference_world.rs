//! Create a new deterministic V1 streaming fixture and traversal routes.
use gana_runtime::{
    alpine_showcase, reference_world, reference_world_route, ReferenceWorldSpec, WorldBundle,
};
use std::{io::Write, path::PathBuf};

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let output = PathBuf::from(
        args.next()
            .ok_or("Usage: gana_reference_world NEW_DIRECTORY [--tiles 1..10] [--seed INTEGER]")?,
    );
    let mut spec = ReferenceWorldSpec::default();
    let mut alpine = false;
    while let Some(arg) = args.next() {
        if arg == "--alpine" {
            alpine = true;
            continue;
        }
        let value = args.next().ok_or("Missing option value")?;
        let value = value.to_str().ok_or("Invalid option value")?;
        match arg.to_str() {
            Some("--tiles") => {
                spec.tiles_per_side = value.parse().map_err(|_| "Invalid tile count")?
            }
            Some("--seed") => spec.seed = value.parse().map_err(|_| "Invalid seed")?,
            _ => return Err(format!("Unknown option {}", arg.to_string_lossy())),
        }
    }
    if output.exists() {
        return Err("Output directory already exists".into());
    }
    let walk = reference_world_route(spec, false)?;
    let vehicle = reference_world_route(spec, true)?;
    let scene = if alpine {
        alpine_showcase(spec)?
    } else {
        reference_world(spec)?
    };
    WorldBundle::export_new_with_terrain_bundles(&output, &scene, 1000.)?;
    for (name, contents) in [("route-walk.json", walk), ("route-vehicle.json", vehicle)] {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output.join(name))
            .map_err(|e| e.to_string())?;
        file.write_all(contents.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    println!(
        "Created {} km by {} km reference fixture at {} (seed {})",
        spec.tiles_per_side,
        spec.tiles_per_side,
        output.display(),
        spec.seed
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
