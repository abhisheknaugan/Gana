//! Inspect and resolve persisted world change layers.
use gana_runtime::{WorldBundle, WorldChangeLayers, WorldLayerEdit};
use std::{ffi::OsString, path::Path};

const USAGE: &str = "Usage: gana_world_layers inspect BUNDLE LAYERS | resolve BUNDLE LAYERS OUTPUT | enable|disable BUNDLE LAYERS ID OUTPUT | move BUNDLE LAYERS ID INDEX OUTPUT | bake BUNDLE LAYERS COUNT OUTPUT | enable-many|disable-many BUNDLE LAYERS ID,ID,... OUTPUT";

fn run(args: &[OsString]) -> Result<(), String> {
    let command = args.first().and_then(|s| s.to_str()).ok_or(USAGE)?;
    let (bundle_path, layer_path) = match args.get(1).zip(args.get(2)) {
        Some((bundle, layers)) => (bundle, layers),
        None => return Err(USAGE.into()),
    };
    let bundle = WorldBundle::open(Path::new(bundle_path))?;
    let mut layers = WorldChangeLayers::load(Path::new(layer_path), &bundle)?;
    let id = |s: &OsString| {
        s.to_str()
            .ok_or("Invalid layer ID")?
            .parse::<u64>()
            .map_err(|_| "Invalid layer ID".to_string())
    };
    match (command, &args[3..]) {
        ("inspect", []) => {
            for (index, layer) in layers.layers().iter().enumerate() {
                println!(
                    "{index}: {} {} {} ({} objects)",
                    layer.id(),
                    if layer.enabled() {
                        "enabled"
                    } else {
                        "disabled"
                    },
                    layer.name(),
                    layer.patch().len()
                );
            }
        }
        ("resolve", [output]) => layers.resolved().save(Path::new(output))?,
        ("enable" | "disable", [layer_id, output]) => {
            layers.set_enabled(id(layer_id)?, command == "enable", &bundle)?;
            layers.save(Path::new(output))?;
        }
        ("enable-many" | "disable-many", [ids, output]) => {
            let ids = ids.to_str().ok_or("Invalid layer IDs")?;
            let edits: Result<Vec<_>, String> = ids
                .split(',')
                .map(|value| {
                    let id = value
                        .parse::<u64>()
                        .map_err(|_| "Invalid layer ID".to_string())?;
                    Ok(WorldLayerEdit::SetEnabled {
                        id,
                        enabled: command == "enable-many",
                    })
                })
                .collect();
            layers.apply_edits(&edits?, &bundle)?;
            layers.save(Path::new(output))?;
        }
        ("bake", [count, output]) => {
            let count = count
                .to_str()
                .ok_or("Invalid layer count")?
                .parse::<usize>()
                .map_err(|_| "Invalid layer count")?;
            layers.bake_prefix(count, &bundle)?;
            layers.save(Path::new(output))?;
        }
        ("move", [layer_id, index, output]) => {
            let index = index
                .to_str()
                .ok_or("Invalid layer index")?
                .parse::<usize>()
                .map_err(|_| "Invalid layer index")?;
            layers.move_to(id(layer_id)?, index, &bundle)?;
            layers.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Err(error) = run(&args) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
