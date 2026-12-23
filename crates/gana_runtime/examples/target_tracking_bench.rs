//! Synthetic CPU benchmark for moving-target path replanning.
use gana_core::HeightField;
use gana_runtime::{NavAgent, NavBuildSettings, NavMesh, NavObstacles};
use std::{collections::BTreeSet, hint::black_box, time::Instant};

fn main() -> Result<(), String> {
    let field = HeightField::flat(33, 33, 1., 0.)?;
    let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())?;
    let obstacles = NavObstacles::new(&mesh);
    let frames = 200;
    for threshold in [0., 0.25] {
        let mut agent = NavAgent::new(&obstacles, [-12., 0., 0.], 2., 0.1)?;
        let mut replans = 0;
        let start = Instant::now();
        for frame in 0..frames {
            let target = [12., 0., if frame % 2 == 0 { 0. } else { 0.1 }];
            replans +=
                usize::from(agent.set_target_if_moved(black_box(target), threshold, &obstacles)?);
            black_box(agent.path());
        }
        println!(
            "threshold={threshold} frames={frames} replans={replans} mean_us={:.3}",
            start.elapsed().as_secs_f64() * 1e6 / frames as f64
        );
    }
    Ok(())
}
