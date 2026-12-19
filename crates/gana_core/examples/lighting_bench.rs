use gana_core::Mesh;
use std::{hint::black_box, time::Instant};

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 1000);
    let side = 200u32;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for y in 0..=side {
        for x in 0..=side {
            vertices.push([x as f32, 0., y as f32]);
            if x < side && y < side {
                let i = y * (side + 1) + x;
                triangles.push([i, i + side + 1, i + 1]);
                triangles.push([i + 1, i + side + 1, i + side + 2]);
            }
        }
    }
    for smooth in [false, true] {
        let mut samples = Vec::with_capacity(count);
        for _ in 0..count {
            let v = vertices.clone();
            let t = triangles.clone();
            let normals = smooth.then(|| vec![[0., 1., 0.]; v.len()]);
            let start = Instant::now();
            let mut mesh = Mesh::new(v, t).expect("valid grid");
            if let Some(normals) = normals {
                mesh = mesh.with_vertex_normals(normals).expect("valid normals");
            }
            samples.push(start.elapsed());
            black_box(mesh);
        }
        samples.sort_unstable();
        println!(
            "{} -- {count} runs, median {:.3} ms, max {:.3} ms",
            if smooth { "smooth" } else { "flat" },
            samples[count / 2].as_secs_f64() * 1000.,
            samples[count - 1].as_secs_f64() * 1000.
        );
    }
}
