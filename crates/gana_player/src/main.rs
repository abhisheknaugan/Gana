#[cfg(windows)]
mod gl;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod particles;
#[cfg(windows)]
mod window;

use gana_player::{packaged_scene_path, GamePackage};
use std::path::PathBuf;

struct Options {
    scene: PathBuf,
    smoke: bool,
    ticks: Option<u32>,
}

fn options(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let mut scene = None;
    let mut smoke = false;
    let mut ticks = None;
    while let Some(arg) = args.next() {
        if arg == "--scene" {
            scene = Some(PathBuf::from(
                args.next().ok_or("Expected a path after --scene")?,
            ));
        } else if arg == "--smoke-test" {
            smoke = true;
        } else if arg == "--headless-ticks" {
            let value = args.next().ok_or("Expected a tick count")?;
            let count: u32 = value
                .to_str()
                .ok_or("Invalid tick count")?
                .parse()
                .map_err(|_| "Invalid tick count")?;
            if count > 1_000_000 {
                return Err("Tick count exceeds limit".into());
            }
            ticks = Some(count);
        } else {
            return Err(format!("Unknown argument: {}", arg.to_string_lossy()));
        }
    }
    if smoke && ticks.is_some() {
        return Err("Choose either smoke or headless mode".into());
    }
    let scene = match scene {
        Some(path) => path,
        None => packaged_scene_path(&std::env::current_exe().map_err(|e| e.to_string())?)?,
    };
    Ok(Options {
        scene,
        smoke,
        ticks,
    })
}

fn run() -> Result<(), String> {
    let options = options(std::env::args_os().skip(1))?;
    let package = GamePackage::load(&options.scene)?;
    let mut session = package.start()?;
    if let Some(ticks) = options.ticks {
        for _ in 0..ticks {
            session.advance(1. / 60.)?;
            session.drain_graph_signals();
            session.drain_trigger_events();
            session.drain_cinematic_events();
            session.drain_audio_interactions();
        }
        println!(
            "Player headless: {ticks} ticks, {} objects",
            session.scene().objects.len()
        );
        return Ok(());
    }
    #[cfg(windows)]
    {
        window::run(package, session, options.smoke)
    }
    #[cfg(not(windows))]
    {
        let _ = (package, session, options.smoke);
        Err("Native player rendering is currently available on Windows. Use --headless-ticks on this platform.".into())
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana Player: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &[&str]) -> Result<Options, String> {
        options(args.iter().map(std::ffi::OsString::from))
    }
    #[test]
    fn rejects_invalid_arguments() {
        assert!(parse(&["--scene"]).is_err());
        assert!(parse(&["--headless-ticks", "1000001"]).is_err());
        assert!(parse(&["--smoke-test", "--headless-ticks", "1"]).is_err());
        assert!(parse(&["--unknown"]).is_err());
        assert_eq!(
            parse(&["--scene", "test", "--headless-ticks", "2"])
                .unwrap()
                .ticks,
            Some(2)
        );
    }
}
