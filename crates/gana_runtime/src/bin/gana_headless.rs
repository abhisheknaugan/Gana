use gana_core::scene_io;
use gana_runtime::{run_headless, MAX_HEADLESS_TICKS};
use std::io::Read;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("Usage: gana_headless SCENE_OR_BUNDLE [TICKS] [--verify-repeat]")?;
    let mut ticks = None;
    let mut verify_repeat = false;
    for arg in args {
        if arg == "--verify-repeat" && !verify_repeat {
            verify_repeat = true;
        } else if ticks.is_none() {
            ticks = Some(
                arg.to_str()
                    .ok_or("Invalid tick count")?
                    .parse::<u64>()
                    .map_err(|_| "Invalid tick count")?,
            );
        } else {
            return Err("Invalid arguments".into());
        }
    }
    let ticks = ticks.unwrap_or(600);
    if ticks > MAX_HEADLESS_TICKS {
        return Err("Tick limit exceeded".into());
    }
    let path = std::path::Path::new(&path);
    let scene = if path.is_dir() {
        scene_io::load_bundle(path)?
    } else {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        scene_io::decode(&text)?
    };
    let report = run_headless(&scene, ticks)?;
    if verify_repeat && run_headless(&scene, ticks)? != report {
        return Err("Repeated headless runs produced different results".into());
    }
    println!("Ticks: {}\nGraph signals: {}\nTrigger events: {}\nCinematic events: {}\nAudio interactions: {}\nFinal position: {:?}\nFingerprint: {:016x}",
        report.ticks, report.graph_signals, report.trigger_events, report.cinematic_events,
        report.audio_interactions, report.final_position, report.fingerprint);
    if verify_repeat {
        println!("Repeat verification: passed");
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana headless: {error}");
        std::process::exit(1);
    }
}
