//! Verify a kinematic vehicle against streamed reference-world collision.
use gana_player::world::StreamedGame;
use std::{path::PathBuf, time::Instant};

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_vehicle_verify WORLD TILES SPEED [--max-cell-bytes BYTES]";
    let mut args = std::env::args_os().skip(1);
    let world = PathBuf::from(args.next().ok_or(USAGE)?);
    let tiles = args
        .next()
        .and_then(|s| s.to_str()?.parse::<u32>().ok())
        .ok_or(USAGE)?;
    let speed = args
        .next()
        .and_then(|s| s.to_str()?.parse::<f32>().ok())
        .ok_or(USAGE)?;
    let mut budget = None;
    if let Some(flag) = args.next() {
        if flag != "--max-cell-bytes" {
            return Err(USAGE.into());
        }
        budget = Some(
            args.next()
                .and_then(|s| s.to_str()?.parse::<u64>().ok())
                .ok_or(USAGE)?,
        );
    }
    if args.next().is_some()
        || !(1..=10).contains(&tiles)
        || !speed.is_finite()
        || !(2. ..=100.).contains(&speed)
        || budget == Some(0)
    {
        return Err(USAGE.into());
    }
    let (mut game, _, mut session) = StreamedGame::start(&world)?;
    let start = Instant::now();
    let report = game.verify_reference_vehicle(&mut session, tiles, speed, budget)?;
    println!(
        "{{\"requested_speed\":{speed},\"peak_speed\":{:.3},\"ticks\":{},\"waypoints_reached\":{},\"grounded_ticks\":{},\"blocked_ticks\":{},\"origin_shifts\":{},\"scene_installs\":{},\"peak_resident_cells\":{},\"peak_estimated_cell_bytes\":{},\"distance_travelled\":{:.3},\"wall_seconds\":{:.3}}}",
        report.peak_speed, report.ticks, report.waypoints_reached, report.grounded_ticks,
        report.blocked_ticks, report.origin_shifts, report.scene_installs,
        report.peak_resident_cells, report.peak_estimated_cell_bytes,
        report.distance_travelled, start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Vehicle verification failed: {error}");
        std::process::exit(1);
    }
}
