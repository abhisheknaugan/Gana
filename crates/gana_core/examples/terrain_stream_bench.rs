//! Synthetic terrain cache benchmark with a moving camera.
use gana_core::{HeightField, TerrainChunkCache, TerrainLodView, TerrainStreamView};
use std::time::Instant;

fn main() -> Result<(), String> {
    let side = 257usize;
    let heights = (0..side * side)
        .map(|i| {
            let (x, z) = ((i % side) as f32, (i / side) as f32);
            (x * 0.09).sin() * (z * 0.07).cos() * 8.
        })
        .collect();
    let field = HeightField::new(side, side, 1., heights)?;
    let view = TerrainLodView {
        vertical_fov: 1.,
        viewport_height: 1080,
        max_pixels: 2.,
    };
    let mut cache = TerrainChunkCache::new(&field, 16)?;
    let start = Instant::now();
    let cold = cache.update_screen(&field, [0., 15., 0.], 48., None, view)?;
    let cold_time = start.elapsed();
    let start = Instant::now();
    for _ in 0..30 {
        cache.update_screen(&field, [0., 15., 0.], 48., None, view)?;
    }
    println!(
        "257x257 synthetic terrain, {} cold chunks in {:?}, warm mean {:?}",
        cold.built,
        cold_time,
        start.elapsed() / 30
    );
    let start = Instant::now();
    let mut built = 0;
    for i in 0..30 {
        built += cache
            .update_screen_budgeted(
                &field,
                None,
                TerrainStreamView {
                    camera: [i as f32 * 2., 15., 0.],
                    radius: 48.,
                    lod: view,
                    max_new_chunks: 4,
                },
            )?
            .built;
    }
    println!(
        "30 moving updates, {built} rebuilt chunks in {:?}",
        start.elapsed()
    );
    Ok(())
}
