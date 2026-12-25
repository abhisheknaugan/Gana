//! Inspect a model's dependencies and static-import compatibility without writing files.
use gana_assets::{
    import_gltf, import_obj, inspect_gltf_compatibility, inspect_gltf_dependencies,
    inspect_obj_compatibility, inspect_obj_dependencies,
};
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_asset_inspect MODEL [--convert]";
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let convert = match args.next() {
        None => false,
        Some(flag) if flag == "--convert" => true,
        _ => return Err(USAGE.into()),
    };
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let path = Path::new(&path);
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (notices, dependencies) = match extension.as_str() {
        "gltf" | "glb" => (
            inspect_gltf_compatibility(path)?,
            inspect_gltf_dependencies(path)?,
        ),
        "obj" => (
            inspect_obj_compatibility(path)?,
            inspect_obj_dependencies(path)?,
        ),
        _ => return Err("Supported model formats are glTF, GLB and OBJ".into()),
    };
    for notice in &notices {
        println!("Notice {}: {}", notice.location, notice.message);
    }
    let mut unavailable = 0;
    for dependency in &dependencies {
        match &dependency.fingerprint {
            Ok(fingerprint) => println!("Dependency {}: {fingerprint}", dependency.uri),
            Err(error) => {
                println!("Dependency {}: unavailable ({error})", dependency.uri);
                unavailable += 1;
            }
        }
    }
    println!(
        "{} notices, {} external dependencies, {unavailable} unavailable",
        notices.len(),
        dependencies.len()
    );
    if convert {
        let asset = if extension == "obj" {
            import_obj(path)?
        } else {
            import_gltf(path)?
        };
        let mesh = &asset.mesh;
        println!(
            "Converted mesh {}: {} vertices, {} triangles, {} materials, {} textures, bounds {:?}",
            asset.id,
            mesh.vertices().len(),
            mesh.triangles().len(),
            mesh.materials().len(),
            mesh.textures().len(),
            mesh.bounds()
        );
    }
    if unavailable != 0 {
        return Err("One or more external dependencies are unavailable".into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana asset inspection: {error}");
        std::process::exit(1);
    }
}
