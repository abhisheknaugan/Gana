//! Verify streamed traversal at vehicle-scale speeds using the character controller.
use gana_player::world::StreamedGame;
use std::{path::PathBuf, time::Instant};

fn run() -> Result<(), String> {
    const USAGE: &str =
        "Usage: gana_speed_verify WORLD TILES SPEED [--hlod DIRECTORY] [--max-cell-bytes BYTES]";
    let mut args = std::env::args_os().skip(1);
    let world = PathBuf::from(args.next().ok_or(USAGE)?);
    let tiles = args
        .next()
        .and_then(|v| v.to_str().and_then(|s| s.parse::<u32>().ok()))
        .ok_or(USAGE)?;
    let speed = args
        .next()
        .and_then(|v| v.to_str().and_then(|s| s.parse::<f32>().ok()))
        .ok_or(USAGE)?;
    if !(1..=10).contains(&tiles) || !speed.is_finite() || !(0.1..=100.).contains(&speed) {
        return Err(USAGE.into());
    }
    let mut hlod_path = None;
    let mut max_cell_bytes = None;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match flag.to_str() {
            Some("--hlod") if hlod_path.is_none() => hlod_path = Some(PathBuf::from(value)),
            Some("--max-cell-bytes") if max_cell_bytes.is_none() => {
                let bytes = value
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or(USAGE)?;
                if bytes == 0 {
                    return Err(USAGE.into());
                }
                max_cell_bytes = Some(bytes);
            }
            _ => return Err(USAGE.into()),
        }
    }
    let mut hlod = hlod_path
        .as_deref()
        .map(gana_runtime::WorldHlodBundle::open)
        .transpose()?;
    let (mut game, _, mut session) = StreamedGame::start(&world)?;
    let start = Instant::now();
    let report =
        game.verify_reference_speed(&mut session, tiles, speed, hlod.as_mut(), max_cell_bytes)?;
    println!(
        "{{\"requested_speed\":{speed},\"peak_horizontal_speed\":{:.3},\"ticks\":{},\"waypoints_reached\":{},\"grounded_ticks\":{},\"origin_shifts\":{},\"scene_installs\":{},\"peak_resident_cells\":{},\"peak_estimated_cell_bytes\":{},\"distance_travelled\":{:.3},\"hlod_selected_ticks\":{},\"peak_hlod_proxies\":{},\"wall_seconds\":{:.3}}}",
        report.peak_horizontal_speed, report.ticks, report.waypoints_reached,
        report.grounded_ticks, report.origin_shifts, report.scene_installs,
        report.peak_resident_cells, report.peak_estimated_cell_bytes, report.distance_travelled,
        report.hlod_selected_ticks, report.peak_hlod_proxies, start.elapsed().as_secs_f64()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Speed verification failed: {error}");
        std::process::exit(1);
    }
}
