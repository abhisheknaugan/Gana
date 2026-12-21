//! Synthetic CPU cost of extracting and sorting transparent particle instances.
use gana_runtime::{EmitterSettings, ParticleEmitter};
use std::{hint::black_box, time::Instant};

fn main() {
    let mut emitter = ParticleEmitter::new(
        EmitterSettings {
            capacity: 20_000,
            rate: 0.,
            ..Default::default()
        },
        42,
    )
    .unwrap();
    for i in 0..20_000 {
        let z = ((i * 7919) % 20_000) as f32 * 0.01;
        emitter.burst(1, [0., 0., z]).unwrap();
    }
    let mut out = Vec::with_capacity(emitter.live_count());
    for sorted in [false, true] {
        for _ in 0..3 {
            if sorted {
                emitter
                    .instances_back_to_front([0.; 3], [0., 0., 1.], &mut out)
                    .unwrap();
            } else {
                emitter.instances(&mut out);
            }
            black_box(&out);
        }
        let start = Instant::now();
        for _ in 0..30 {
            if sorted {
                emitter
                    .instances_back_to_front([0.; 3], [0., 0., 1.], &mut out)
                    .unwrap();
            } else {
                emitter.instances(&mut out);
            }
            black_box(&out);
        }
        println!(
            "sorted={sorted} particles={} mean_ms={:.3}",
            out.len(),
            start.elapsed().as_secs_f64() * 1000. / 30.
        );
    }
}
