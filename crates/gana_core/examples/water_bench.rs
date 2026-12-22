use gana_core::{water_mesh, MeshAsset, Scene, SceneObject, WaterSurfaceIndex, WaterWaves};
use std::{hint::black_box, time::Instant};

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(400)
        .clamp(1, 10_000);
    let queries = std::env::args()
        .nth(2)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(500)
        .clamp(1, 100_000);
    let mut scene = Scene::default();
    let mesh = scene
        .add_asset(MeshAsset::new("Water".into(), water_mesh().unwrap()).unwrap())
        .unwrap();
    for i in 0..count {
        scene.objects.push(SceneObject {
            id: i as u64 + 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Water".into(),
            transform: gana_core::Transform {
                position: [(i % 100) as f32 * 2., 0., (i / 100) as f32 * 2.],
                ..Default::default()
            },
        });
    }
    let points: Vec<_> = (0..queries)
        .map(|i| {
            let n = i % count;
            [(n % 100) as f32 * 2., -0.5, (n / 100) as f32 * 2.]
        })
        .collect();
    let waves = WaterWaves::gentle();
    let start = Instant::now();
    let direct: Vec<_> = points
        .iter()
        .map(|&p| scene.water_wave_at(black_box(p), 0.7, &waves).unwrap())
        .collect();
    let direct_time = start.elapsed();
    let start = Instant::now();
    let index = WaterSurfaceIndex::new(&scene).unwrap();
    let build_time = start.elapsed();
    let start = Instant::now();
    let cached: Vec<_> = points
        .iter()
        .map(|&p| index.water_wave_at(black_box(p), 0.7, &waves).unwrap())
        .collect();
    let query_time = start.elapsed();
    assert_eq!(direct, cached);
    black_box(cached);
    println!("{count} water objects, {queries} queries: direct {:.3} ms, index build {:.3} ms, indexed {:.3} ms",
        direct_time.as_secs_f64()*1000., build_time.as_secs_f64()*1000., query_time.as_secs_f64()*1000.);
}
