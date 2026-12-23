//! Compare repeated scene raycasts with a reused terrain index.
use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset, Transform};
use std::{hint::black_box, time::Instant};

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let count: usize = args
        .next()
        .map_or(Ok(1000), |v| v.parse().map_err(|_| "Invalid ray count"))?;
    if !(1..=100_000).contains(&count) || args.next().is_some() {
        return Err("Use a ray count from 1 to 100000".into());
    }
    let field = HeightField::flat(33, 33, 1., 2.)?;
    let mut scene = Scene::default();
    let mesh = scene.add_asset(MeshAsset::new("Terrain".into(), field.to_mesh()?)?)?;
    scene.terrains.push(TerrainAsset { mesh, field });
    for i in 0..16 {
        scene.objects.push(SceneObject {
            id: i + 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: format!("Terrain {i}"),
            transform: Transform {
                position: [i as f32 * 40., 0., 0.],
                ..Default::default()
            },
        });
    }
    let ray = |i: usize| [((i % 16) * 40) as f32 + (i % 7) as f32, 20., 1.];
    let start = Instant::now();
    let mut expected = Vec::with_capacity(count);
    for i in 0..count {
        expected.push(scene.terrain_raycast(ray(i), [0., -1., 0.], 30., None)?);
    }
    let direct = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let index = scene.terrain_surface_index()?;
    for (i, hit) in expected.iter().enumerate() {
        let actual = index.raycast(ray(i), [0., -1., 0.], 30., None)?;
        if &actual != hit {
            return Err("Terrain query results differ".into());
        }
        black_box(actual);
    }
    let cached = start.elapsed().as_secs_f64() * 1000.;
    println!(
        "{{\"rays\":{count},\"terrains\":16,\"scene_ms\":{direct:.3},\"indexed_ms\":{cached:.3}}}"
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
