//! Validate supported sources in a project folder without modifying them.
use gana_assets::{
    audit_gltf_characters, audit_gltf_static_nodes, scan_content_folder, ContentAudit,
    ContentDetails, ContentKind,
};
use json::JsonValue;
use std::path::Path;

fn bounds_json(min: [f32; 3], max: [f32; 3]) -> JsonValue {
    json::object! { min: json::array![min[0], min[1], min[2]], max: json::array![max[0], max[1], max[2]] }
}

fn run() -> Result<bool, String> {
    const USAGE: &str = "Usage: gana_asset_audit FOLDER [--json] [--strict] [--characters]";
    let mut args = std::env::args_os().skip(1);
    let folder = args.next().ok_or(USAGE)?;
    let (mut json_output, mut strict, mut characters) = (false, false, false);
    for flag in args {
        if flag == "--json" && !json_output {
            json_output = true;
        } else if flag == "--strict" && !strict {
            strict = true;
        } else if flag == "--characters" && !characters {
            characters = true;
        } else {
            return Err(USAGE.into());
        }
    }
    let catalog = scan_content_folder(Path::new(&folder))?;
    let mut audit = ContentAudit::new(&catalog);
    while !audit.is_complete() {
        audit.step(32);
    }
    let mut failures = 0usize;
    let mut character_failures = 0usize;
    let mut notices = 0usize;
    let mut entries = JsonValue::new_array();
    for (asset, entry) in catalog.assets.iter().zip(audit.results()) {
        let previous_failures = failures;
        let previous_character_failures = character_failures;
        let mut static_failed = false;
        let path = entry.source.to_string_lossy().replace('\\', "/");
        let kind = match asset.kind {
            ContentKind::Model => "model",
            ContentKind::Texture => "texture",
            ContentKind::Audio => "audio",
        };
        let mut item = json::object! { path: path.as_str(), kind: kind };
        let character_source = characters
            && asset.kind == ContentKind::Model
            && asset
                .relative_path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("gltf") || s.eq_ignore_ascii_case("glb"));
        let mut static_skipped = false;
        match &entry.result {
            Err(error)
                if character_source && error == "Skinned or morph nodes are not supported" =>
            {
                static_skipped = true;
                item["static_check"] = "Skipped for skinned or morph scene".into();
                if !json_output {
                    println!("STATIC CHECK SKIPPED {path}: skinned or morph scene");
                }
            }
            Err(error) => {
                failures += 1;
                item["error"] = error.as_str().into();
                if !json_output {
                    println!("ERROR {path}: {error}");
                }
            }
            Ok(result) => {
                notices += result.notices.len();
                failures += usize::from(!result.missing_dependencies.is_empty());
                item["details"] = match result.details {
                    ContentDetails::Model {
                        vertices,
                        triangles,
                    } => {
                        json::object! { vertices: vertices, triangles: triangles }
                    }
                    ContentDetails::Texture { width, height } => {
                        json::object! { width: width, height: height }
                    }
                    ContentDetails::Audio {
                        sample_rate,
                        channels,
                        seconds,
                    } => {
                        json::object! { sample_rate: sample_rate, channels: channels, seconds: seconds }
                    }
                };
                let mut warnings = JsonValue::new_array();
                for notice in &result.notices {
                    warnings.push(json::object! { location: notice.location.as_str(), message: notice.message.as_str() }).map_err(|e| e.to_string())?;
                    if !json_output {
                        println!("NOTICE {path} {}: {}", notice.location, notice.message);
                    }
                }
                item["notices"] = warnings;
                let mut missing = JsonValue::new_array();
                for (uri, error) in &result.missing_dependencies {
                    missing
                        .push(json::object! { uri: uri.as_str(), error: error.as_str() })
                        .map_err(|e| e.to_string())?;
                    if !json_output {
                        println!("ERROR {path}: {uri}: {error}");
                    }
                }
                item["missing_dependencies"] = missing;
            }
        }
        if character_source {
            let root = catalog.root.canonicalize().map_err(|e| e.to_string())?;
            let audit = root
                .join(&asset.relative_path)
                .canonicalize()
                .map_err(|e| e.to_string())
                .and_then(|source| {
                    if !source.starts_with(&root) || !source.is_file() {
                        return Err("Character source leaves the project folder".into());
                    }
                    audit_gltf_characters(&source)
                });
            match audit {
                Err(error) => {
                    character_failures += 1;
                    item["character_error"] = error.as_str().into();
                    if !json_output {
                        println!("ERROR {path} characters: {error}");
                    }
                }
                Ok(nodes) => {
                    if static_skipped && nodes.is_empty() {
                        character_failures += 1;
                        item["character_error"] = "No skinned mesh nodes to audit".into();
                    }
                    let mut results = JsonValue::new_array();
                    for node in nodes {
                        let mut result = json::object! { node: node.node };
                        if let Some(name) = node.name {
                            result["name"] = name.into();
                        }
                        match node.result {
                            Ok(summary) => {
                                result["summary"] = json::object! { vertices: summary.vertices, triangles: summary.triangles,
                                joints: summary.joints, animation_clips: summary.animation_clips,
                                morph_targets: summary.morph_targets, morph_animations: summary.morph_animations };
                                result["summary"]["bounds"] =
                                    bounds_json(summary.bounds_min, summary.bounds_max);
                                if !json_output {
                                    println!("CHARACTER {path} node {}: {summary:?}", node.node);
                                }
                            }
                            Err(error) => {
                                character_failures += 1;
                                result["error"] = error.as_str().into();
                                if !json_output {
                                    println!("ERROR {path} node {}: {error}", node.node);
                                }
                            }
                        }
                        results.push(result).map_err(|e| e.to_string())?;
                    }
                    item["characters"] = results;
                }
            }
            if static_skipped {
                let static_audit = root
                    .join(&asset.relative_path)
                    .canonicalize()
                    .map_err(|e| e.to_string())
                    .and_then(|source| {
                        if !source.starts_with(&root) || !source.is_file() {
                            return Err("Static source leaves the project folder".into());
                        }
                        audit_gltf_static_nodes(&source)
                    });
                match static_audit {
                    Err(error) => {
                        static_failed = true;
                        item["static_error"] = error.as_str().into();
                        if !json_output {
                            println!("ERROR {path} static scene: {error}");
                        }
                    }
                    Ok(nodes) => {
                        let mut results = JsonValue::new_array();
                        for node in nodes {
                            let mut result = json::object! { node: node.node };
                            match node.result {
                                Ok(summary) => {
                                    result["summary"] = json::object! { vertices: summary.vertices, triangles: summary.triangles,
                                    bounds: bounds_json(summary.bounds_min, summary.bounds_max) };
                                }
                                Err(error) => {
                                    static_failed = true;
                                    result["error"] = error.as_str().into();
                                    if !json_output {
                                        println!("ERROR {path} static node {}: {error}", node.node);
                                    }
                                }
                            }
                            results.push(result).map_err(|e| e.to_string())?;
                        }
                        item["static_nodes"] = results;
                        item["static_check"] = "Audited default scene nodes individually".into();
                    }
                }
            }
        }
        if (static_failed || character_failures > previous_character_failures)
            && failures == previous_failures
        {
            failures += 1;
        }
        if json_output {
            entries.push(item).map_err(|e| e.to_string())?;
        }
    }
    if json_output {
        let mut report = json::object! { version: 1, sources: catalog.assets.len(), failures: failures, notices: notices, character_failures: character_failures };
        report["entries"] = entries;
        println!("{}", report.dump());
    } else {
        println!(
            "{} sources, {failures} failures, {notices} notices, {character_failures} character failures",
            catalog.assets.len()
        );
    }
    Ok(failures == 0 && (!strict || notices == 0))
}

fn main() {
    match run() {
        Ok(true) => (),
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("Gana asset audit: {error}");
            std::process::exit(2);
        }
    }
}
