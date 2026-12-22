//! Synthetic local-space projection and bake cost on a regular triangle grid.
use gana_core::{bake_decal, project_decal, Affine, DecalBakeSettings, Material, Mesh};
use std::{hint::black_box, time::Instant};

fn main() {
    let side = 200u32;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for y in 0..=side {
        for x in 0..=side {
            vertices.push([x as f32, y as f32, 0.]);
        }
    }
    for y in 0..side {
        for x in 0..side {
            let a = y * (side + 1) + x;
            triangles.extend([
                [a, a + 1, a + side + 1],
                [a + 1, a + side + 2, a + side + 1],
            ]);
        }
    }
    let source = Mesh::new(vertices, triangles).unwrap();
    let settings = DecalBakeSettings {
        projector: Affine {
            translation: [100., 100., 0.],
            ..Default::default()
        },
        half_size: [5., 5., 1.],
        min_facing: 0.5,
        surface_offset: 0.001,
        triangle_limit: 10_000,
        material: Material::default(),
        texture: None,
    };
    for bake in [false, true] {
        let start = Instant::now();
        for _ in 0..10 {
            if bake {
                black_box(bake_decal(&source, &settings).unwrap());
            } else {
                black_box(
                    project_decal(
                        &source,
                        Affine::default(),
                        settings.projector,
                        settings.half_size,
                        settings.min_facing,
                        settings.triangle_limit,
                    )
                    .unwrap(),
                );
            }
        }
        println!(
            "bake={bake} source_triangles={} mean_ms={:.3}",
            source.triangles().len(),
            start.elapsed().as_secs_f64() * 1000. / 10.
        );
    }
}
