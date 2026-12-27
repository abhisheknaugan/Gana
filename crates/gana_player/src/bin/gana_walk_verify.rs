//! Run an actual streamed character walk without opening a window.
use gana_player::world::StreamedGame;
use std::{path::PathBuf, time::Instant};

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    const USAGE: &str = "Usage: gana_walk_verify WORLD DISTANCE | WORLD grid TILES";
    let path = PathBuf::from(args.next().ok_or(USAGE)?);
    let mode = args.next().ok_or(USAGE)?;
    let mode = mode.to_str().ok_or(USAGE)?;
    let grid = if mode == "grid" {
        Some(
            args.next()
                .ok_or(USAGE)?
                .to_str()
                .ok_or(USAGE)?
                .parse::<u32>()
                .map_err(|_| USAGE)?,
        )
    } else {
        None
    };
    let distance = if grid.is_none() {
        mode.parse::<f64>().map_err(|_| USAGE)?
    } else {
        0.
    };
    if args.next().is_some()
        || grid.is_some_and(|n| !(1..=10).contains(&n))
        || (grid.is_none() && (!distance.is_finite() || !(1.0..=10_000.0).contains(&distance)))
    {
        return Err(USAGE.into());
    }
    let (mut game, _, mut session) = StreamedGame::start(&path)?;
    let start = Instant::now();
    let report = if let Some(tiles) = grid {
        game.verify_reference_grid(&mut session, tiles)?
    } else {
        game.verify_walk(&mut session, distance)?
    };
    println!(
        "{{\"ticks\":{},\"waypoints_reached\":{},\"grounded_ticks\":{},\"origin_shifts\":{},\"scene_installs\":{},\"peak_resident_cells\":{},\"peak_estimated_cell_bytes\":{},\"distance_travelled\":{:.3},\"wall_seconds\":{:.3}}}",
        report.ticks, report.waypoints_reached, report.grounded_ticks, report.origin_shifts,
        report.scene_installs, report.peak_resident_cells, report.peak_estimated_cell_bytes,
        report.distance_travelled, start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Walk verification failed: {error}");
        std::process::exit(1);
    }
}
