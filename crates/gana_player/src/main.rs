#[cfg(windows)]
mod frame_profile;
#[cfg(windows)]
mod gl;
#[cfg(windows)]
mod lighting;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod particles;
#[cfg(windows)]
mod pass_timer;
#[cfg(windows)]
mod reflection_probe;
#[cfg(windows)]
mod scene_passes;
#[cfg(windows)]
mod shadows;
#[cfg(windows)]
mod streamed_virtual_textures;
#[cfg(windows)]
mod window;
#[cfg(windows)]
mod world_window;

use gana_player::{packaged_scene_path, GamePackage};
use std::path::PathBuf;

struct Options {
    scene: Option<PathBuf>,
    world: Option<PathBuf>,
    world_check: bool,
    world_play: bool,
    world_hlod: Option<PathBuf>,
    world_layers: Option<PathBuf>,
    layer_script: Option<PathBuf>,
    distant_hlod: bool,
    checkpoint: Option<(PathBuf, u128)>,
    world_smoke: bool,
    observers: Vec<[f64; 2]>,
    smoke: bool,
    clustered_lighting: bool,
    profile_frames: Option<usize>,
    profile_traverse: Option<[f32; 2]>,
    ticks: Option<u32>,
}

fn options(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let mut scene = None;
    let mut smoke = false;
    let mut clustered_lighting = false;
    let mut profile_frames = None;
    let mut profile_traverse = None;
    let mut ticks = None;
    let mut world = None;
    let mut world_check = false;
    let mut world_play = false;
    let mut world_hlod = None;
    let mut world_layers = None;
    let mut layer_script = None;
    let mut distant_hlod = false;
    let mut checkpoint_dir = None;
    let mut world_id = None;
    let mut world_smoke = false;
    let mut observers = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--scene" {
            scene = Some(PathBuf::from(
                args.next().ok_or("Expected a path after --scene")?,
            ));
        } else if arg == "--world" {
            world = Some(PathBuf::from(
                args.next().ok_or("Expected a directory after --world")?,
            ));
        } else if arg == "--world-smoke" {
            world_smoke = true;
        } else if arg == "--world-play" {
            world_play = true;
        } else if arg == "--world-hlod" {
            world_hlod = Some(PathBuf::from(
                args.next().ok_or("Expected an HLOD directory")?,
            ));
        } else if arg == "--world-layers" {
            if world_layers.is_some() {
                return Err("Duplicate --world-layers".into());
            }
            world_layers = Some(PathBuf::from(
                args.next().ok_or("Expected a world layer document")?,
            ));
        } else if arg == "--layer-script" {
            if layer_script.is_some() {
                return Err("Duplicate --layer-script".into());
            }
            layer_script = Some(PathBuf::from(args.next().ok_or("Expected a layer script")?));
        } else if arg == "--distant-hlod" {
            if distant_hlod {
                return Err("Duplicate --distant-hlod".into());
            }
            distant_hlod = true;
        } else if arg == "--checkpoint-dir" {
            if checkpoint_dir.is_some() {
                return Err("Duplicate checkpoint directory".into());
            }
            checkpoint_dir = Some(PathBuf::from(
                args.next().ok_or("Expected a checkpoint directory")?,
            ));
        } else if arg == "--world-id" {
            if world_id.is_some() {
                return Err("Duplicate world ID".into());
            }
            let value = args.next().ok_or("Expected a hexadecimal world ID")?;
            let value = value.to_str().ok_or("Invalid world ID")?;
            let value = value.strip_prefix("0x").unwrap_or(value);
            if value.is_empty() || value.len() > 32 || !value.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("World ID must be a nonzero hexadecimal 128-bit value".into());
            }
            let id = u128::from_str_radix(value, 16).map_err(|_| "Invalid world ID")?;
            if id == 0 {
                return Err("World ID must be nonzero".into());
            }
            world_id = Some(id);
        } else if arg == "--world-check" {
            world_check = true;
        } else if arg == "--observer" {
            let mut point = [0.0_f64; 2];
            for axis in &mut point {
                let value = args.next().ok_or("Expected X and Z after --observer")?;
                *axis = value
                    .to_str()
                    .ok_or("Invalid observer")?
                    .parse()
                    .map_err(|_| "Invalid observer")?;
                if !(*axis).is_finite() {
                    return Err("Observer must be finite".into());
                }
            }
            if observers.len() >= 10_000 {
                return Err("Too many observers".into());
            }
            observers.push(point);
        } else if arg == "--smoke-test" {
            smoke = true;
        } else if arg == "--clustered-lighting" {
            clustered_lighting = true;
        } else if arg == "--profile-traverse" {
            if profile_traverse.is_some() {
                return Err("Duplicate profile traversal".into());
            }
            let mut read_axis = || -> Result<f32, String> {
                let value = args.next().ok_or("Expected X and Z profile offsets")?;
                let value: f32 = value
                    .to_str()
                    .ok_or("Invalid profile offset")?
                    .parse()
                    .map_err(|_| "Invalid profile offset")?;
                if !value.is_finite() {
                    return Err("Profile offsets must be finite".into());
                }
                Ok(value)
            };
            let offset = [read_axis()?, read_axis()?];
            if offset == [0.; 2] {
                return Err("Profile traversal must move the camera".into());
            }
            profile_traverse = Some(offset);
        } else if arg == "--profile-frames" {
            if profile_frames.is_some() {
                return Err("Duplicate frame profile option".into());
            }
            let count = args.next().ok_or("Expected a frame profile count")?;
            let count: usize = count
                .to_str()
                .ok_or("Invalid frame profile count")?
                .parse()
                .map_err(|_| "Invalid frame profile count")?;
            if !(1..=10_000).contains(&count) {
                return Err("Frame profile count must be between 1 and 10000".into());
            }
            profile_frames = Some(count);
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
    if clustered_lighting && (ticks.is_some() || world_check) {
        return Err("Clustered lighting requires an interactive graphics session".into());
    }
    if profile_frames.is_some() && (smoke || world_smoke || ticks.is_some() || world_check) {
        return Err("Frame profiling requires an interactive graphics session".into());
    }
    if profile_traverse.is_some() && (world.is_some() || profile_frames.is_none_or(|n| n < 2)) {
        return Err("--profile-traverse requires a scene and at least two profile frames".into());
    }
    if world.is_some()
        && (scene.is_some() || (smoke && !world_play) || (ticks.is_some() && !world_play))
    {
        return Err("--world cannot be combined with scene or simulation modes".into());
    }
    if world.is_none() && (world_check || world_smoke || world_play || !observers.is_empty()) {
        return Err("World options require --world".into());
    }
    if world_play && (world_check || world_smoke || !observers.is_empty()) {
        return Err("--world-play uses the authored spawn and cannot be combined with preview or check options".into());
    }
    if world_hlod.is_some() && !world_play {
        return Err("--world-hlod requires --world-play".into());
    }
    if world_layers.is_some() && !world_play {
        return Err("--world-layers requires --world-play".into());
    }
    if layer_script.is_some() && (world_layers.is_none() || ticks.is_none()) {
        return Err("--layer-script requires --world-layers and --headless-ticks".into());
    }
    if distant_hlod && (world_hlod.is_none() || !world_play || ticks.is_some()) {
        return Err("--distant-hlod requires interactive --world-play and --world-hlod".into());
    }
    let checkpoint = match (checkpoint_dir, world_id) {
        (None, None) => None,
        (Some(dir), Some(id)) if world_play && (ticks.is_none() || layer_script.is_some()) && !dir.as_os_str().is_empty() => {
            Some((dir, id))
        }
        _ => {
            return Err("Checkpoint directory and world ID require interactive --world-play or a headless layer script".into())
        }
    };
    if world_check && world_smoke {
        return Err("Choose either world check or world smoke".into());
    }
    if !world_check && observers.len() > 1 {
        return Err("Multiple observers require --world-check".into());
    }
    if world.is_none() && scene.is_none() {
        scene = Some(packaged_scene_path(
            &std::env::current_exe().map_err(|e| e.to_string())?,
        )?);
    }
    Ok(Options {
        scene,
        world,
        world_check,
        world_play,
        world_hlod,
        world_layers,
        layer_script,
        distant_hlod,
        checkpoint,
        world_smoke,
        observers,
        smoke,
        clustered_lighting,
        profile_frames,
        profile_traverse,
        ticks,
    })
}

fn run() -> Result<(), String> {
    let options = options(std::env::args_os().skip(1))?;
    #[cfg(not(windows))]
    let _ = (
        options.clustered_lighting,
        options.profile_frames,
        options.profile_traverse,
    );
    if let Some(path) = &options.world {
        if options.world_play {
            let (mut game, package, mut session) = gana_player::world::StreamedGame::start(path)?;
            let mut layers = if let Some(path) = &options.world_layers {
                let mut layers = game.current_world_layers()?;
                let mut history = gana_runtime::WorldLayerHistory::new(1, 1)?;
                let mut transforms = gana_runtime::WorldChangeHistory::new(1)?;
                game.load_world_layers(path, &mut layers, &mut history, &mut transforms)?;
                game.wait_for_session(&mut session)?;
                println!("World layers: {} loaded", layers.layers().len());
                Some(layers)
            } else {
                None
            };
            if let Some(ticks) = options.ticks {
                if let Some(path) = &options.layer_script {
                    let script = gana_player::layer_script::LayerScript::load(path)?;
                    let checkpoint = options
                        .checkpoint
                        .as_ref()
                        .map(|(dir, id)| {
                            gana_runtime::SaveStore::new(dir.clone(), 1).map(|store| (store, *id))
                        })
                        .transpose()?;
                    let events = script.run(
                        &mut game,
                        &mut session,
                        &mut layers,
                        ticks,
                        checkpoint.as_ref().map(|(store, id)| (store, *id)),
                    )?;
                    println!("World layer script: {events} events completed");
                } else {
                    game.advance_ticks(&mut session, ticks)?;
                }
                if let Some(path) = &options.world_hlod {
                    let mut bundle = gana_runtime::WorldHlodBundle::open(path)?;
                    let (_, mut tree) = game.prepare_hlod(&session, &mut bundle)?;
                    let selection = tree.select(session.character().position)?;
                    println!("World HLOD: {} selected proxies", selection.proxies.len());
                }
                println!(
                    "Streamed player: {ticks} ticks, {} resident objects",
                    session.scene().objects.len()
                );
                return Ok(());
            }
            #[cfg(windows)]
            {
                return window::run_streamed(
                    package,
                    session,
                    game,
                    options.smoke,
                    options.clustered_lighting,
                    options.profile_frames,
                    options.world_hlod.as_deref(),
                    options.distant_hlod,
                    options
                        .checkpoint
                        .as_ref()
                        .map(|(dir, id)| (dir.as_path(), *id)),
                    layers,
                );
            }
            #[cfg(not(windows))]
            {
                let _ = (package, options.checkpoint, options.distant_hlod, layers);
                return Err(
                    "Streamed player graphics require Windows. Use --headless-ticks.".into(),
                );
            }
        }
        if options.world_check {
            let observers = if options.observers.is_empty() {
                vec![[0., 0.]]
            } else {
                options.observers
            };
            return gana_player::world::check_route(path, &observers);
        }
        #[cfg(windows)]
        {
            return world_window::run(
                path,
                options.observers.first().copied(),
                options.world_smoke,
                options.clustered_lighting,
                options.profile_frames,
            );
        }
        #[cfg(not(windows))]
        {
            return Err(if options.world_smoke {
                "World smoke requires Windows graphics."
            } else {
                "World preview graphics require Windows. Use --world-check."
            }
            .into());
        }
    }
    let package = GamePackage::load(options.scene.as_deref().ok_or("Missing scene")?)?;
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
        window::run(
            package,
            session,
            options.smoke,
            options.clustered_lighting,
            options.profile_frames,
            options.profile_traverse,
        )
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
        assert!(parse(&[
            "--scene",
            "s",
            "--headless-ticks",
            "1",
            "--clustered-lighting"
        ])
        .is_err());
        assert!(parse(&["--world", "w", "--world-check", "--clustered-lighting"]).is_err());
        assert!(parse(&["--scene", "s", "--profile-frames"]).is_err());
        for count in ["0", "10001", "invalid"] {
            assert!(parse(&["--scene", "s", "--profile-frames", count]).is_err());
        }
        assert!(parse(&[
            "--scene",
            "s",
            "--profile-frames",
            "1",
            "--profile-frames",
            "2"
        ])
        .is_err());
        assert!(parse(&[
            "--scene",
            "s",
            "--profile-frames",
            "1",
            "--headless-ticks",
            "1"
        ])
        .is_err());
        assert!(parse(&["--scene", "s", "--profile-frames", "1", "--smoke-test"]).is_err());
        assert!(parse(&["--world", "w", "--world-check", "--profile-frames", "1"]).is_err());
        assert!(parse(&["--scene", "s", "--profile-frames", "10000"]).is_ok());
        assert!(parse(&[
            "--scene",
            "s",
            "--profile-frames",
            "2",
            "--profile-traverse",
            "20",
            "-8"
        ])
        .is_ok());
        for args in [
            vec!["--scene", "s", "--profile-traverse", "1", "2"],
            vec![
                "--scene",
                "s",
                "--profile-frames",
                "1",
                "--profile-traverse",
                "1",
                "2",
            ],
            vec![
                "--scene",
                "s",
                "--profile-frames",
                "2",
                "--profile-traverse",
                "NaN",
                "1",
            ],
            vec![
                "--scene",
                "s",
                "--profile-frames",
                "2",
                "--profile-traverse",
                "0",
                "0",
            ],
            vec![
                "--world",
                "w",
                "--world-play",
                "--profile-frames",
                "2",
                "--profile-traverse",
                "1",
                "2",
            ],
        ] {
            assert!(parse(&args).is_err());
        }
        assert!(
            parse(&["--scene", "s", "--clustered-lighting"])
                .unwrap()
                .clustered_lighting
        );
        assert!(parse(&["--unknown"]).is_err());
        assert!(parse(&["--world"]).is_err());
        assert!(parse(&["--world", "w", "--scene", "s"]).is_err());
        assert!(parse(&["--world", "w", "--world-hlod", "h"]).is_err());
        assert!(parse(&["--world", "w", "--world-play", "--world-hlod", "h"]).is_ok());
        assert!(parse(&["--world", "w", "--world-layers", "l"]).is_err());
        assert!(parse(&["--world", "w", "--world-play", "--world-layers", "l"]).is_ok());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--world-layers",
            "l",
            "--world-layers",
            "m"
        ])
        .is_err());
        assert!(parse(&["--world", "w", "--world-play", "--distant-hlod"]).is_err());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--world-hlod",
            "h",
            "--distant-hlod"
        ])
        .is_ok());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--world-hlod",
            "h",
            "--distant-hlod",
            "--headless-ticks",
            "1"
        ])
        .is_err());
        assert!(parse(&["--world", "w", "--world-play", "--checkpoint-dir", "s"]).is_err());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--checkpoint-dir",
            "s",
            "--world-id",
            "0"
        ])
        .is_err());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--checkpoint-dir",
            "s",
            "--world-id",
            "2a"
        ])
        .is_ok());
        assert!(parse(&[
            "--world",
            "w",
            "--world-play",
            "--checkpoint-dir",
            "s",
            "--world-id",
            "2a",
            "--headless-ticks",
            "1"
        ])
        .is_err());
        assert!(parse(&["--observer", "NaN", "0"]).is_err());
        assert!(parse(&["--world", "w", "--world-check", "--observer", "1", "2"]).is_ok());
        assert_eq!(
            parse(&["--scene", "test", "--headless-ticks", "2"])
                .unwrap()
                .ticks,
            Some(2)
        );
    }
}
