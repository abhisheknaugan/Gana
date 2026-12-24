//! Synthetic scene save/load timings for flat, stepped and irregular terrain.
//! Run with cargo run --release -p gana_core --example terrain_scene_save_bench.
use gana_core::{scene_io, HeightField, MeshAsset, Scene, TerrainAsset};
use std::{hint::black_box, time::Instant};

fn main() {
    let side = 257;
    let mut seed = 17u32;
    for pattern in ["flat", "stepped", "irregular"] {
        let heights = (0..side * side)
            .map(|i| match pattern {
                "flat" => 2.,
                "stepped" => ((i % side) / 16) as f32,
                _ => {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 8) as f32 / 16777216.
                }
            })
            .collect();
        let field = HeightField::new(side, side, 1., heights).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        let start = Instant::now();
        let encoded = black_box(scene_io::encode(black_box(&scene)).unwrap());
        let save = start.elapsed();
        let start = Instant::now();
        let decoded = black_box(scene_io::decode(black_box(&encoded)).unwrap());
        let load = start.elapsed();
        assert_eq!(decoded, scene);
        println!(
            "{pattern}: {} bytes, save {:.2} ms, load {:.2} ms",
            encoded.len(),
            save.as_secs_f64() * 1000.,
            load.as_secs_f64() * 1000.
        );
    }
}
