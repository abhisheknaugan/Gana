//! Inspect a model's dependencies and static-import compatibility without writing files.
use gana_assets::{
    import_gltf, import_obj, inspect_gltf_compatibility, inspect_gltf_dependencies,
    inspect_obj_compatibility, inspect_obj_dependencies, DependencyInspection, ImportNotice,
};
use gana_core::MeshAsset;
use json::JsonValue;
use std::path::Path;

fn json_report(
    notices: &[ImportNotice],
    dependencies: &[DependencyInspection],
    conversion: Option<&Result<MeshAsset, String>>,
) -> Result<JsonValue, String> {
    let mut notice_list = JsonValue::new_array();
    for notice in notices {
        notice_list.push(json::object! { location: notice.location.as_str(), message: notice.message.as_str() }).map_err(|e| e.to_string())?;
    }
    let mut dependency_list = JsonValue::new_array();
    for dependency in dependencies {
        let mut item = json::object! { uri: dependency.uri.as_str() };
        match &dependency.fingerprint {
            Ok(fingerprint) => {
                item["fingerprint"] = fingerprint.as_str().into();
            }
            Err(error) => {
                item["error"] = error.as_str().into();
            }
        }
        dependency_list.push(item).map_err(|e| e.to_string())?;
    }
    let converted = match conversion {
        None => JsonValue::Null,
        Some(Err(error)) => json::object! { error: error.as_str() },
        Some(Ok(asset)) => {
            let mesh = &asset.mesh;
            let bounds = mesh.bounds();
            json::object! {
                id: format!("{:016x}", asset.id), vertices: mesh.vertices().len(),
                triangles: mesh.triangles().len(), materials: mesh.materials().len(),
                textures: mesh.textures().len(),
                bounds: [[bounds[0][0], bounds[0][1], bounds[0][2]], [bounds[1][0], bounds[1][1], bounds[1][2]]]
            }
        }
    };
    let mut report = json::object! { version: 1 };
    report["notices"] = notice_list;
    report["dependencies"] = dependency_list;
    report["conversion"] = converted;
    Ok(report)
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_asset_inspect MODEL [--convert] [--json]";
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let mut convert = false;
    let mut json_output = false;
    for flag in args {
        if flag == "--convert" && !convert {
            convert = true;
        } else if flag == "--json" && !json_output {
            json_output = true;
        } else {
            return Err(USAGE.into());
        }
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
    let conversion = convert.then(|| {
        if extension == "obj" {
            import_obj(path)
        } else {
            import_gltf(path)
        }
    });
    let unavailable = dependencies
        .iter()
        .filter(|dependency| dependency.fingerprint.is_err())
        .count();
    if json_output {
        println!(
            "{}",
            json_report(&notices, &dependencies, conversion.as_ref())?.dump()
        );
    } else {
        for notice in &notices {
            println!("Notice {}: {}", notice.location, notice.message);
        }
        for dependency in &dependencies {
            match &dependency.fingerprint {
                Ok(fingerprint) => println!("Dependency {}: {fingerprint}", dependency.uri),
                Err(error) => {
                    println!("Dependency {}: unavailable ({error})", dependency.uri);
                }
            }
        }
        println!(
            "{} notices, {} external dependencies, {unavailable} unavailable",
            notices.len(),
            dependencies.len()
        );
        if let Some(Ok(asset)) = &conversion {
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
    }
    if let Some(Err(error)) = conversion {
        return Err(error);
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
