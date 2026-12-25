//! Validate supported sources in a project folder without modifying them.
use gana_assets::{scan_content_folder, ContentAudit, ContentDetails, ContentKind};
use json::JsonValue;
use std::path::Path;

fn run() -> Result<bool, String> {
    const USAGE: &str = "Usage: gana_asset_audit FOLDER [--json] [--strict]";
    let mut args = std::env::args_os().skip(1);
    let folder = args.next().ok_or(USAGE)?;
    let (mut json_output, mut strict) = (false, false);
    for flag in args {
        if flag == "--json" && !json_output {
            json_output = true;
        } else if flag == "--strict" && !strict {
            strict = true;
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
    let mut notices = 0usize;
    let mut entries = JsonValue::new_array();
    for (asset, entry) in catalog.assets.iter().zip(audit.results()) {
        let path = entry.source.to_string_lossy().replace('\\', "/");
        let kind = match asset.kind {
            ContentKind::Model => "model",
            ContentKind::Texture => "texture",
            ContentKind::Audio => "audio",
        };
        let mut item = json::object! { path: path.as_str(), kind: kind };
        match &entry.result {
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
        if json_output {
            entries.push(item).map_err(|e| e.to_string())?;
        }
    }
    if json_output {
        let mut report = json::object! { version: 1, sources: catalog.assets.len(), failures: failures, notices: notices };
        report["entries"] = entries;
        println!("{}", report.dump());
    } else {
        println!(
            "{} sources, {failures} failures, {notices} notices",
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
