use gana_core::Mesh;
use std::time::Instant;

fn main() {
    let side = 250u32;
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
    let mesh = Mesh::new(vertices, triangles).unwrap();
    let start = Instant::now();
    let (lod, report) = mesh.generate_lod(32).unwrap();
    println!(
        "{report:?} in {:?}, content id {}",
        start.elapsed(),
        lod.content_id()
    );
}
