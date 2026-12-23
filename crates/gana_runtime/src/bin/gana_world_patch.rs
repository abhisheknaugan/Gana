//! Inspect, reverse, compose and apply world patch files.
use gana_runtime::{WorldBundle, WorldChangePatch, WorldChanges};
use std::{ffi::OsString, path::Path};

fn run(args: &[OsString]) -> Result<(), String> {
    let command = args.first().and_then(|s| s.to_str()).ok_or(USAGE)?;
    match (command, &args[1..]) {
        ("inspect", [input]) => {
            let patch = WorldChangePatch::load(Path::new(input))?;
            let cells = patch.affected_cells();
            println!("Objects: {}\nCells: {}", patch.len(), cells.len());
            for cell in cells.iter().take(20) {
                println!("  {}, {}", cell.x, cell.z);
            }
            if cells.len() > 20 {
                println!("  {} more cells", cells.len() - 20);
            }
        }
        ("diff", [before, after, output]) => {
            let before = WorldChanges::load(Path::new(before))?;
            let after = WorldChanges::load(Path::new(after))?;
            WorldChangePatch::between(&before, &after).save(Path::new(output))?;
        }
        ("inverse", [input, output]) => {
            WorldChangePatch::load(Path::new(input))?
                .inverse()
                .save(Path::new(output))?;
        }
        ("compose", [first, second, output]) => {
            let first = WorldChangePatch::load(Path::new(first))?;
            let second = WorldChangePatch::load(Path::new(second))?;
            first.then(&second)?.save(Path::new(output))?;
        }
        ("apply", [bundle, changes, patch, output]) => {
            let bundle = WorldBundle::open(Path::new(bundle))?;
            let mut changes = WorldChanges::load(Path::new(changes))?;
            let patch = WorldChangePatch::load(Path::new(patch))?;
            changes.apply_patch(&patch, &bundle)?;
            changes.save(Path::new(output))?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

const USAGE: &str = "Usage: gana_world_patch inspect PATCH | diff BEFORE AFTER OUTPUT | inverse PATCH OUTPUT | compose FIRST SECOND OUTPUT | apply BUNDLE CHANGES PATCH OUTPUT";

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Err(error) = run(&args) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
