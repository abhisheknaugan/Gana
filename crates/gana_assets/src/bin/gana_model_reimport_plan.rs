//! Inspect or verify model reimports without changing project files.
use gana_assets::{plan_model_reimports_in_project, reimport_changed_models, AssetRegistry};
use gana_core::scene_io;
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_model_reimport_plan PROJECT_ROOT REGISTRY SCENE_OR_BUNDLE [--verify] CHANGED_PATH...";
    let mut args = std::env::args_os().skip(1);
    let root = args.next().ok_or(USAGE)?;
    let registry_path = args.next().ok_or(USAGE)?;
    let scene_path = args.next().ok_or(USAGE)?;
    let mut verify = false;
    let mut paths = Vec::new();
    for arg in args {
        if arg == "--verify" && !verify {
            verify = true;
        } else {
            let path = arg.to_str().ok_or(USAGE)?;
            if path.starts_with("--") {
                return Err(USAGE.into());
            }
            paths.push(path.to_owned());
        }
    }
    if paths.is_empty() {
        return Err(USAGE.into());
    }
    let mut registry = AssetRegistry::load(Path::new(&registry_path))?;
    let scene_path = Path::new(&scene_path);
    let mut scene = scene_io::load_scene(scene_path)?;
    let changed = paths
        .iter()
        .map(|path| {
            registry
                .find(path)?
                .ok_or_else(|| format!("Unknown registry path: {path}"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let plans = plan_model_reimports_in_project(
        Path::new(&root),
        &registry,
        &scene,
        changed.iter().copied(),
    )?;
    let mut entries = json::JsonValue::new_array();
    if verify {
        for result in reimport_changed_models(Path::new(&root), &mut registry, &mut scene, changed)?
        {
            entries.push(json::object! { path: result.plan.path.as_str(), source: result.plan.scene_source.to_string(),
                old_mesh: format!("{:016x}", result.plan.old_mesh), new_mesh: format!("{:016x}", result.new_mesh),
                fingerprint: result.fingerprint.as_str() }).map_err(|e| e.to_string())?;
        }
    } else {
        for plan in plans {
            entries
                .push(
                    json::object! { path: plan.path.as_str(), source: plan.scene_source.to_string(),
                    old_mesh: format!("{:016x}", plan.old_mesh) },
                )
                .map_err(|e| e.to_string())?;
        }
    }
    let mut report = json::object! { version: 1, verified: verify };
    report["models"] = entries;
    println!("{}", report.dump());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana model reimport plan: {error}");
        std::process::exit(1);
    }
}
