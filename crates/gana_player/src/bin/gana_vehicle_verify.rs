//! Verify a kinematic vehicle against streamed reference-world collision.
use gana_player::world::StreamedGame;
use std::{path::PathBuf, time::Instant};

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_vehicle_verify WORLD TILES SPEED [--hlod DIRECTORY] [--max-cell-bytes BYTES]";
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
    let mut hlod_path = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match flag.to_str() {
            Some("--max-cell-bytes") if budget.is_none() => {
                budget = Some(
                    value
                        .to_str()
                        .and_then(|s| s.parse::<u64>().ok())
                        .ok_or(USAGE)?,
                );
            }
            Some("--hlod") if hlod_path.is_none() => hlod_path = Some(PathBuf::from(value)),
            _ => return Err(USAGE.into()),
        }
    }
    if !(1..=10).contains(&tiles)
        || !speed.is_finite()
        || !(2. ..=100.).contains(&speed)
        || budget == Some(0)
    {
        return Err(USAGE.into());
    }
    let mut hlod = hlod_path
        .as_deref()
        .map(gana_runtime::WorldHlodBundle::open)
        .transpose()?;
    let (mut game, _, mut session) = StreamedGame::start(&world)?;
    let start = Instant::now();
    let report =
        game.verify_reference_vehicle_with_hlod(&mut session, tiles, speed, hlod.as_mut(), budget)?;
    println!(
        "{{\"requested_speed\":{speed},\"peak_speed\":{:.3},\"ticks\":{},\"waypoints_reached\":{},\"grounded_ticks\":{},\"blocked_ticks\":{},\"origin_shifts\":{},\"scene_installs\":{},\"peak_resident_cells\":{},\"peak_estimated_cell_bytes\":{},\"distance_travelled\":{:.3},\"hlod_selected_ticks\":{},\"hlod_selected_rebased_ticks\":{},\"peak_hlod_proxies\":{},\"wall_seconds\":{:.3}}}",
        report.peak_speed, report.ticks, report.waypoints_reached, report.grounded_ticks,
        report.blocked_ticks, report.origin_shifts, report.scene_installs,
        report.peak_resident_cells, report.peak_estimated_cell_bytes,
        report.distance_travelled, report.hlod_selected_ticks, report.hlod_selected_rebased_ticks, report.peak_hlod_proxies, start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Vehicle verification failed: {error}");
        std::process::exit(1);
    }
}
