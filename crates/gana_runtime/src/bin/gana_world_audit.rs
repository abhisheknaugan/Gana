//! Audit exported world cells without modifying the world.
use gana_runtime::{WorldAuditOptions, WorldBundle};
use json::JsonValue;
use std::path::Path;

fn run() -> Result<bool, String> {
    const USAGE: &str =
        "Usage: gana_world_audit DIRECTORY [--json] [--max-cell-bytes N] [--shared-resources]";
    let mut args = std::env::args_os().skip(1);
    let root = args.next().ok_or(USAGE)?;
    let (mut json_output, mut budget) = (false, None);
    let mut shared_resources = false;
    while let Some(flag) = args.next() {
        if flag == "--json" && !json_output {
            json_output = true;
        } else if flag == "--shared-resources" && !shared_resources {
            shared_resources = true;
        } else if flag == "--max-cell-bytes" && budget.is_none() {
            budget = Some(
                args.next()
                    .and_then(|v| v.to_str().and_then(|s| s.parse::<u64>().ok()))
                    .filter(|n| *n > 0)
                    .ok_or(USAGE)?,
            );
        } else {
            return Err(USAGE.into());
        }
    }
    let world = WorldBundle::open(Path::new(&root))?;
    let audit = world.audit_with_options(WorldAuditOptions {
        max_cell_bytes: budget,
        check_shared_resources: shared_resources,
    })?;
    let mut cells = JsonValue::new_array();
    let mut failures = 0;
    for cell in &audit.cells {
        failures += usize::from(!cell.errors.is_empty());
        if json_output {
            let mut item = json::object! { x: cell.cell.x, z: cell.cell.z };
            if let Some(bytes) = cell.serialized_bytes {
                item["bytes"] = bytes.into();
            }
            if let Some(objects) = cell.objects {
                item["objects"] = objects.into();
            }
            let mut errors = JsonValue::new_array();
            for error in &cell.errors {
                errors.push(error.as_str()).map_err(|e| e.to_string())?;
            }
            item["errors"] = errors;
            cells.push(item).map_err(|e| e.to_string())?;
        } else {
            println!(
                "Cell ({}, {}): {:?} bytes, {:?} objects",
                cell.cell.x, cell.cell.z, cell.serialized_bytes, cell.objects
            );
            for error in &cell.errors {
                println!("  ERROR {error}");
            }
        }
    }
    if json_output {
        let mut report =
            json::object! { version: 1, failures: failures, cell_count: audit.cells.len() };
        report["cells"] = cells;
        println!("{}", report.dump());
    } else {
        println!("{} cells, {failures} failed", audit.cells.len());
    }
    Ok(audit.is_valid())
}

fn main() {
    match run() {
        Ok(true) => (),
        Ok(false) => std::process::exit(1),
        Err(error) => {
            eprintln!("Gana world audit: {error}");
            std::process::exit(2);
        }
    }
}
