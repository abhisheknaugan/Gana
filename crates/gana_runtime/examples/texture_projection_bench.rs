//! Synthetic CPU benchmark for projected texture footprints.
use gana_core::{Affine, Material, Mesh, MeshAsset, Scene, Texture};
use gana_runtime::{RenderBatch, RenderInstance, TextureProjection};
use std::{hint::black_box, time::Instant};

fn main() -> Result<(), String> {
    let mesh = Mesh::new(
        vec![[-0.1, -0.1, 0.], [0.1, -0.1, 0.], [0., 0.1, 0.]],
        vec![[0, 1, 2]],
    )?
    .with_materials(vec![Material::default()], vec![0])?
    .with_textures(
        vec![[0., 0.], [1., 0.], [0.5, 1.]],
        vec![Texture::new(1, 1, vec![255; 4])?],
        vec![Some(0)],
    )?;
    let mut scene = Scene::default();
    let id = scene.add_asset(MeshAsset::new("benchmark".into(), mesh)?)?;
    let batches = [RenderBatch {
        mesh: id,
        material: None,
        mirrored: false,
        instances: (0..10_000)
            .map(|i| RenderInstance {
                object: i + 1,
                world: Affine {
                    translation: [
                        (i % 100) as f32 * 0.02 - 1.,
                        (i / 100) as f32 * 0.02 - 1.,
                        0.,
                    ],
                    ..Affine::default()
                },
            })
            .collect(),
    }];
    let matrix = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    let mut projection = TextureProjection::default();
    let start = Instant::now();
    projection.update(&scene, &batches, matrix, [1920, 1080])?;
    let cold = start.elapsed();
    let start = Instant::now();
    for _ in 0..30 {
        projection.update(black_box(&scene), black_box(&batches), matrix, [1920, 1080])?;
        black_box(projection.pixels(id));
    }
    println!(
        "10,000 instances, 1920x1080, CPU projection: cold {:.3} ms, warm mean {:.3} ms",
        cold.as_secs_f64() * 1000.,
        start.elapsed().as_secs_f64() * 1000. / 30.
    );
    let start = Instant::now();
    for _ in 0..30 {
        projection.update_detailed(
            black_box(&scene),
            black_box(&batches),
            matrix,
            [1920, 1080],
            10_000,
        )?;
        black_box(projection.pixels(id));
    }
    println!(
        "10,000 projected triangles, detailed mean {:.3} ms",
        start.elapsed().as_secs_f64() * 1000. / 30.
    );
    Ok(())
}
