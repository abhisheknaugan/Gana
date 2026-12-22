//! Compare stationary and swept emitter advancement on a synthetic particle pool.
use gana_runtime::{EmitterSettings, ParticleEmitter};
use std::{hint::black_box, time::Instant};

fn main() {
    for radius in [0., 4.] {
        let start = Instant::now();
        for _ in 0..20 {
            let mut emitter = ParticleEmitter::new(
                EmitterSettings {
                    capacity: 20_000,
                    rate: 0.,
                    emission_radius: radius,
                    ..Default::default()
                },
                42,
            )
            .unwrap();
            black_box(emitter.burst(20_000, [0.; 3]).unwrap());
        }
        println!(
            "radius={radius} burst_20000_mean_ms={:.3}",
            start.elapsed().as_secs_f64() * 1000. / 20.
        );
    }
    for moving in [false, true] {
        let mut emitter = ParticleEmitter::new(
            EmitterSettings {
                capacity: 20_000,
                rate: 0.,
                lifetime: [10., 10.],
                ..Default::default()
            },
            42,
        )
        .unwrap();
        emitter.burst(20_000, [0.; 3]).unwrap();
        let start = Instant::now();
        for i in 0..120 {
            let x = if moving { i as f32 * 0.01 } else { 0. };
            black_box(
                emitter
                    .advance_swept(
                        1. / 60.,
                        [x, 0., 0.],
                        [x + if moving { 0.01 } else { 0. }, 0., 0.],
                        [0.; 3],
                    )
                    .unwrap(),
            );
        }
        println!(
            "moving={moving} particles={} mean_ms={:.3}",
            emitter.live_count(),
            start.elapsed().as_secs_f64() * 1000. / 120.
        );
    }
}
