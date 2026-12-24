use gana_core::scene_io;
use gana_runtime::{run_headless, MAX_HEADLESS_TICKS};
use std::io::Read;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("Usage: gana_headless SCENE [TICKS]")?;
    let ticks = match args.next() {
        Some(value) => value
            .to_str()
            .ok_or("Invalid tick count")?
            .parse::<u64>()
            .map_err(|_| "Invalid tick count")?,
        None => 600,
    };
    if args.next().is_some() || ticks > MAX_HEADLESS_TICKS {
        return Err("Invalid arguments or tick limit exceeded".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let scene = scene_io::decode(&text)?;
    let report = run_headless(&scene, ticks)?;
    println!("Ticks: {}\nGraph signals: {}\nTrigger events: {}\nCinematic events: {}\nAudio interactions: {}\nFinal position: {:?}\nFingerprint: {:016x}",
        report.ticks, report.graph_signals, report.trigger_events, report.cinematic_events,
        report.audio_interactions, report.final_position, report.fingerprint);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana headless: {error}");
        std::process::exit(1);
    }
}
