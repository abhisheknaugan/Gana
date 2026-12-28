//! Export and query read-only dependency snapshots.
use gana_assets::{AssetId, AssetRegistry, DiskDependencyIndex};
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_dependency_index build REGISTRY INDEX | affected INDEX ID... | source INDEX ID | find INDEX PATH";
    let mut args = std::env::args_os().skip(1);
    let action = args.next().ok_or(USAGE)?;
    let first = args.next().ok_or(USAGE)?;
    if action == "build" {
        let output = args.next().ok_or(USAGE)?;
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        AssetRegistry::load(Path::new(&first))?.save_dependency_index(Path::new(&output))?;
    } else if action == "find" {
        let path = args.next().ok_or(USAGE)?.into_string().map_err(|_| USAGE)?;
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let mut index = DiskDependencyIndex::open(Path::new(&first))?;
        match index.find(&path)? {
            Some(id) => println!("{}", id.value()),
            None => return Err("Asset path not found".into()),
        }
    } else if action == "affected" || action == "source" {
        let ids = args
            .map(|arg| {
                let value = arg
                    .to_str()
                    .ok_or(USAGE)?
                    .parse::<u64>()
                    .map_err(|_| USAGE)?;
                AssetId::from_value(value)
            })
            .collect::<Result<Vec<_>, String>>()?;
        if ids.is_empty() || (action == "source" && ids.len() != 1) {
            return Err(USAGE.into());
        }
        let mut index = DiskDependencyIndex::open(Path::new(&first))?;
        if action == "source" {
            println!("{}", index.source(ids[0])?);
        } else {
            for id in index.affected_by_many(ids)? {
                println!("{}\t{}", id.value(), index.source(id)?);
            }
        }
    } else {
        return Err(USAGE.into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
