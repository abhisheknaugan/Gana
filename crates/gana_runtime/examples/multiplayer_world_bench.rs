//! Synthetic shared-world CPU benchmark. Run with --release for measurements.
use gana_core::Scene;
use gana_runtime::{InputFrame, MultiplayerWorld, NetworkInput, PlayerId};
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let players = args.next().map_or(Ok(128), |v| {
        v.parse::<u64>().map_err(|_| "Invalid player count")
    })?;
    let ticks = args.next().map_or(Ok(120), |v| {
        v.parse::<u64>().map_err(|_| "Invalid tick count")
    })?;
    if !(1..=1024).contains(&players) || !(1..=10_000).contains(&ticks) || args.next().is_some() {
        return Err("Usage: multiplayer_world_bench [PLAYERS 1-1024] [TICKS 1-10000]".into());
    }
    let mut world = MultiplayerWorld::new(&Scene::default(), &[], 3)?;
    for id in 1..=players {
        world.join(PlayerId(id), [id as f32 * 2., 0., 0.])?;
    }
    let start = Instant::now();
    for tick in 1..=ticks {
        for id in 1..=players {
            world.receive(
                PlayerId(id),
                NetworkInput {
                    sequence: tick,
                    frame: InputFrame {
                        movement: [if id % 2 == 0 { 1. } else { -1. }, 0.],
                        ..Default::default()
                    },
                },
            )?;
        }
        std::hint::black_box(world.tick()?);
    }
    let elapsed = start.elapsed();
    println!("Synthetic empty scene, {players} players, {ticks} ticks");
    println!(
        "Elapsed: {:.3} ms, average tick: {:.3} ms",
        elapsed.as_secs_f64() * 1000.,
        elapsed.as_secs_f64() * 1000. / ticks as f64
    );
    Ok(())
}
