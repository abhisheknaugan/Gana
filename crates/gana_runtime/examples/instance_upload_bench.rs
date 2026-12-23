//! Synthetic CPU benchmark for full and sparse instance uploads.
use gana_core::{Affine, Transform};
use gana_runtime::{
    pack_instance_updates, InstanceUploadTracker, PackedInstanceUpdate, RenderBatch, RenderInstance,
};
use std::{hint::black_box, time::Instant};

fn payload_bytes(updates: &[PackedInstanceUpdate]) -> usize {
    updates
        .iter()
        .map(|update| match update {
            PackedInstanceUpdate::Write { ranges, .. } => ranges
                .iter()
                .map(|range| std::mem::size_of_val(range.data.as_slice()))
                .sum(),
            PackedInstanceUpdate::Remove(_) => 0,
        })
        .sum()
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let count: usize = args
        .next()
        .map_or(Ok(10_000), |v| v.parse().map_err(|_| "Invalid count"))?;
    let iterations: usize = args
        .next()
        .map_or(Ok(20), |v| v.parse().map_err(|_| "Invalid iterations"))?;
    if !(1..=100_000).contains(&count) || !(1..=100).contains(&iterations) || args.next().is_some()
    {
        return Err("Use count 1..100000 and iterations 1..100".into());
    }
    let mut batches = vec![RenderBatch {
        mesh: 1,
        material: None,
        mirrored: false,
        instances: (0..count)
            .map(|i| RenderInstance {
                object: i as u64,
                world: Affine::from_transform(&Transform {
                    position: [i as f32, 0., 0.],
                    ..Transform::default()
                }),
            })
            .collect(),
    }];
    let mut full = InstanceUploadTracker::default();
    let mut sparse = InstanceUploadTracker::default();
    sparse.update(&batches);
    let mut full_bytes = 0;
    let mut sparse_bytes = 0;
    let start = Instant::now();
    for _ in 0..iterations {
        full.invalidate_device_state();
        let updates = full.update(&batches);
        let packed = pack_instance_updates(&batches, &updates)?;
        full_bytes += payload_bytes(&packed);
        black_box(packed);
    }
    let full_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    for i in 0..iterations {
        batches[0].instances[0].world = Affine::from_transform(&Transform {
            position: [0., (i + 1) as f32, 0.],
            ..Transform::default()
        });
        let updates = sparse.update(&batches);
        let packed = pack_instance_updates(&batches, &updates)?;
        sparse_bytes += payload_bytes(&packed);
        black_box(packed);
    }
    let sparse_ms = start.elapsed().as_secs_f64() * 1000.;
    println!("instances={count} iterations={iterations} full_ms={full_ms:.3} sparse_ms={sparse_ms:.3} full_bytes={full_bytes} sparse_bytes={sparse_bytes}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_payload_byte_count_excludes_removals() {
        let key = gana_runtime::InstanceBufferKey {
            mesh: 1,
            material: None,
            mirrored: false,
            chunk: 0,
        };
        let updates = [
            PackedInstanceUpdate::Write {
                key,
                length: 1,
                ranges: vec![gana_runtime::InstanceDataRange {
                    start: 0,
                    data: vec![0.; gana_runtime::INSTANCE_FLOATS],
                }],
            },
            PackedInstanceUpdate::Remove(key),
        ];
        assert_eq!(payload_bytes(&updates), 100);
    }
}
