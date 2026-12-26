use gana_core::scene_io;
use gana_runtime::{run_headless, MAX_HEADLESS_TICKS};
use std::io::Read;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("Usage: gana_headless SCENE_OR_BUNDLE [TICKS] [--verify-repeat] [--expect-fingerprint HEX16] [--max-distance-limit-error UNITS] [--json]")?;
    let mut ticks = None;
    let mut verify_repeat = false;
    let mut expected = None;
    let mut json = false;
    let mut max_distance_error: Option<f32> = None;
    while let Some(arg) = args.next() {
        if arg == "--verify-repeat" && !verify_repeat {
            verify_repeat = true;
        } else if arg == "--json" && !json {
            json = true;
        } else if arg == "--expect-fingerprint" && expected.is_none() {
            let value = args.next().ok_or("Missing fingerprint")?;
            let hex = value.to_str().ok_or("Invalid fingerprint")?;
            if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Expected a 16-digit hexadecimal fingerprint".into());
            }
            expected = Some(u64::from_str_radix(hex, 16).map_err(|_| "Invalid fingerprint")?);
        } else if arg == "--max-distance-limit-error" && max_distance_error.is_none() {
            let value = args.next().ok_or("Missing distance error budget")?;
            max_distance_error = Some(
                value
                    .to_str()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.)
                    .ok_or("Invalid distance error budget")?,
            );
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
    if expected.is_some_and(|value| value != report.fingerprint) {
        return Err(format!(
            "Fingerprint mismatch, got {:016x}",
            report.fingerprint
        ));
    }
    if verify_repeat && run_headless(&scene, ticks)? != report {
        return Err("Repeated headless runs produced different results".into());
    }
    let distance_budget_passed =
        max_distance_error.is_none_or(|limit| report.peak_distance_limit_error <= limit);
    if json {
        let output = json::object! {
            version: 1, ticks: report.ticks, graph_signals: report.graph_signals,
            trigger_events: report.trigger_events, cinematic_events: report.cinematic_events,
            audio_interactions: report.audio_interactions,
            final_position: report.final_position.to_vec(),
            peak_distance_limit_error: report.peak_distance_limit_error,
            distance_limit_budget_passed: distance_budget_passed,
            fingerprint: format!("{:016x}", report.fingerprint),
            repeat_verified: verify_repeat, fingerprint_verified: expected.is_some()
        };
        println!("{}", json::stringify(output));
        return if distance_budget_passed {
            Ok(())
        } else {
            Err("Distance limit error budget exceeded".into())
        };
    }
    println!("Ticks: {}\nGraph signals: {}\nTrigger events: {}\nCinematic events: {}\nAudio interactions: {}\nFinal position: {:?}\nFingerprint: {:016x}",
        report.ticks, report.graph_signals, report.trigger_events, report.cinematic_events,
        report.audio_interactions, report.final_position, report.fingerprint);
    if verify_repeat {
        println!("Repeat verification: passed");
    }
    println!(
        "Peak distance limit error: {}",
        report.peak_distance_limit_error
    );
    if !distance_budget_passed {
        return Err("Distance limit error budget exceeded".into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana headless: {error}");
        std::process::exit(1);
    }
}
