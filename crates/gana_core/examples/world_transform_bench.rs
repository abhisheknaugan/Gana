use gana_core::{Scene, SceneObject, Transform, WorldTransformCache};
use std::{hint::black_box, time::Instant};

fn main() {
    let objects = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(10_000)
        .clamp(1, 100_000);
    let runs = std::env::args()
        .nth(2)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 1000);
    let scene = Scene {
        objects: (0..objects)
            .map(|i| SceneObject {
                id: i as u64 + 1,
                parent: (i % 8 != 0).then_some(i as u64),
                mesh: None,
                material: None,
                name: format!("Object {i}"),
                transform: Transform {
                    position: [1., 0., 0.],
                    ..Transform::default()
                },
            })
            .collect(),
        ..Scene::default()
    };
    let mut cache = WorldTransformCache::default();
    cache.resolve(&scene).expect("valid scene");
    for cached in [false, true] {
        let mut samples = Vec::with_capacity(runs);
        for _ in 0..runs {
            let start = Instant::now();
            if cached {
                black_box(cache.resolve(black_box(&scene)).expect("valid scene"));
            } else {
                black_box(black_box(&scene).world_transforms().expect("valid scene"));
            }
            samples.push(start.elapsed());
        }
        samples.sort_unstable();
        println!(
            "{}: {objects} objects, {runs} runs, median {:.3} ms, max {:.3} ms",
            if cached { "cached" } else { "recomputed" },
            samples[runs / 2].as_secs_f64() * 1000.,
            samples[runs - 1].as_secs_f64() * 1000.
        );
    }
}
