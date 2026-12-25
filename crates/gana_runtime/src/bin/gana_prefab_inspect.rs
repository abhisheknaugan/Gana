//! Preview a linked prefab sync without changing either input.
use gana_core::{prefab::Prefab, scene_io};
use std::{io::Read, path::Path};

fn read_limited(path: &Path, limit: usize) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > limit {
        return Err("Input exceeds the size limit".into());
    }
    Ok(text)
}

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_prefab_inspect SCENE_OR_BUNDLE PREFAB ROOT_ID [--revert] [--json]";
    let mut args = std::env::args_os().skip(1);
    let scene_path = args.next().ok_or(USAGE)?;
    let prefab_path = args.next().ok_or(USAGE)?;
    let root: u64 = args
        .next()
        .ok_or(USAGE)?
        .to_str()
        .ok_or(USAGE)?
        .parse()
        .map_err(|_| USAGE)?;
    let mut revert = false;
    let mut json_output = false;
    for arg in args {
        if arg == "--revert" && !revert {
            revert = true;
        } else if arg == "--json" && !json_output {
            json_output = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let path = Path::new(&scene_path);
    let scene = if path.is_dir() {
        scene_io::load_bundle(path)?
    } else {
        scene_io::decode(&read_limited(path, scene_io::MAX_SCENE_BYTES)?)?
    };
    let prefab = Prefab::decode(&read_limited(
        Path::new(&prefab_path),
        scene_io::MAX_SCENE_BYTES + 32,
    )?)?;
    let preview = prefab.preview_linked_sync(&scene, root, revert)?;
    if json_output {
        let mut properties = json::JsonValue::new_array();
        for property in &preview.properties {
            properties.push(json::object! {
                template: property.template.to_string(), property: format!("{:?}", property.property),
                preserved: property.preserved
            }).map_err(|e| e.to_string())?;
        }
        let ids = |values: &[u64]| -> Result<json::JsonValue, String> {
            let mut array = json::JsonValue::new_array();
            for id in values {
                array.push(id.to_string()).map_err(|e| e.to_string())?;
            }
            Ok(array)
        };
        let report = json::object! {
            version: 1, root: root.to_string(), revert: revert,
            added: ids(&preview.added)?, removed: ids(&preview.removed)?,
            reparented: ids(&preview.reparented)?, preserved_overrides: preview.preserved_overrides,
            properties: properties
        };
        println!("{}", report.dump());
    } else {
        println!("Prefab root {root}, revert {revert}");
        println!(
            "Added templates: {:?}\nRemoved templates: {:?}\nReparented templates: {:?}",
            preview.added, preview.removed, preview.reparented
        );
        println!("Preserved overrides: {}", preview.preserved_overrides);
        for property in preview.properties {
            println!(
                "Template {} {:?}: {}",
                property.template,
                property.property,
                if property.preserved {
                    "preserved"
                } else {
                    "updated"
                }
            );
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
