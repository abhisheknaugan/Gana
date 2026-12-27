//! Bake static per-cell HLOD proxies for a world bundle.
use gana_runtime::{WorldBundle, WorldHlodBundle, WorldHlodCrossBundle};
use std::path::PathBuf;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    const USAGE: &str =
        "Usage: gana_world_hlod WORLD NEW_OUTPUT DISTANCE [--grid 1..1024] [--hierarchical] [--cross-cell]";
    let world = PathBuf::from(args.next().ok_or(USAGE)?);
    let output = PathBuf::from(args.next().ok_or(USAGE)?);
    let distance: f32 = args
        .next()
        .ok_or(USAGE)?
        .to_str()
        .ok_or(USAGE)?
        .parse()
        .map_err(|_| USAGE)?;
    let mut grid = None;
    let mut hierarchical = false;
    let mut cross_cell = false;
    while let Some(flag) = args.next() {
        if flag == "--grid" && grid.is_none() {
            grid = Some(
                args.next()
                    .ok_or(USAGE)?
                    .to_str()
                    .ok_or(USAGE)?
                    .parse::<u32>()
                    .map_err(|_| USAGE)?,
            );
        } else if flag == "--hierarchical" && !hierarchical {
            hierarchical = true;
        } else if flag == "--cross-cell" && !cross_cell {
            cross_cell = true;
        } else {
            return Err(USAGE.into());
        }
    }
    if !distance.is_finite() || distance <= 0. || grid.is_some_and(|n| !(1..=1024).contains(&n)) {
        return Err(USAGE.into());
    }
    let bundle = WorldBundle::open(&world)?;
    let report = if hierarchical {
        WorldHlodBundle::bake_hierarchical(&bundle, &output, distance, grid)?
    } else {
        WorldHlodBundle::bake_with_grid(&bundle, &output, distance, grid)?
    };
    println!("{report:#?}");
    if cross_cell {
        let report = WorldHlodCrossBundle::bake(&bundle, &output, distance, grid)?;
        println!("{report:#?}");
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("World HLOD bake failed: {error}");
        std::process::exit(1);
    }
}
