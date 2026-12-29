use crate::RenderBatch;
use gana_core::{Affine, Mesh, Scene};
use std::collections::HashMap;

const GRID: [usize; 2] = [64, 36];
const OCCLUDERS: usize = 8;
const TRIANGLES: usize = 2048;
const MIN_INSTANCES: usize = 32;
const DEPTH_BIAS: f32 = 0.0005;

/// CPU visibility work for the most recent presented world frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneOcclusionStats {
    pub tested: usize,
    pub occluders: usize,
    pub triangles: usize,
    pub culled: usize,
}

#[derive(Clone, Copy)]
struct Projected {
    min: [f32; 2],
    max: [f32; 2],
    near: f32,
}

impl Projected {
    fn area(self) -> f32 {
        (self.max[0] - self.min[0]) * (self.max[1] - self.min[1])
    }
}

fn project(matrix: [f32; 16], point: [f32; 3]) -> Option<[f32; 3]> {
    let clip: [f32; 4] = std::array::from_fn(|r| {
        matrix[r] * point[0] + matrix[r + 4] * point[1] + matrix[r + 8] * point[2] + matrix[r + 12]
    });
    if !clip.iter().all(|v| v.is_finite())
        || clip[3] <= 0.00001
        || clip[2] <= -clip[3]
        || clip[2] >= clip[3]
    {
        return None;
    }
    Some([
        clip[0] / clip[3] * 0.5 + 0.5,
        clip[1] / clip[3] * 0.5 + 0.5,
        clip[2] / clip[3] * 0.5 + 0.5,
    ])
}

fn projected_bounds(mesh: &Mesh, world: Affine, matrix: [f32; 16]) -> Option<Projected> {
    let [lo, hi] = mesh.bounds();
    let origin = world.point(lo);
    let base: [f32; 4] = std::array::from_fn(|r| {
        matrix[r] * origin[0]
            + matrix[r + 4] * origin[1]
            + matrix[r + 8] * origin[2]
            + matrix[r + 12]
    });
    // Transform the three box edges once. Every clip-space corner is the
    // origin plus a subset of these edges, even under shear or reflection.
    let edges: [[f32; 4]; 3] = std::array::from_fn(|axis| {
        let v = world.basis[axis];
        let scale = hi[axis] - lo[axis];
        std::array::from_fn(|r| {
            (matrix[r] * v[0] + matrix[r + 4] * v[1] + matrix[r + 8] * v[2]) * scale
        })
    });
    let mut result = Projected {
        min: [f32::INFINITY; 2],
        max: [f32::NEG_INFINITY; 2],
        near: f32::INFINITY,
    };
    for i in 0..8 {
        let clip: [f32; 4] = std::array::from_fn(|r| {
            base[r]
                + if i & 1 != 0 { edges[0][r] } else { 0. }
                + if i & 2 != 0 { edges[1][r] } else { 0. }
                + if i & 4 != 0 { edges[2][r] } else { 0. }
        });
        if !clip.iter().all(|v| v.is_finite())
            || clip[3] <= 0.00001
            || clip[2] <= -clip[3] + 0.00001
            || clip[2] >= clip[3] - 0.00001
        {
            return None;
        }
        let inv_w = 0.5 / clip[3];
        for axis in 0..2 {
            let value = clip[axis] * inv_w + 0.5;
            result.min[axis] = result.min[axis].min(value);
            result.max[axis] = result.max[axis].max(value);
        }
        result.near = result.near.min(clip[2] * inv_w + 0.5);
    }
    if !result
        .min
        .iter()
        .chain(&result.max)
        .chain([&result.near])
        .all(|v| v.is_finite())
    {
        return None;
    }
    // Expand the query slightly to cover rounding in CPU and shader transforms.
    for axis in 0..2 {
        let pad = 0.00001 * (1. + result.min[axis].abs().max(result.max[axis].abs()));
        result.min[axis] -= pad;
        result.max[axis] += pad;
    }
    result.near -= 0.00001;
    Some(result)
}

fn edge(a: [f32; 3], b: [f32; 3], x: f32, y: f32) -> f32 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}

fn rasterize(
    grid: &mut [f32],
    mesh: &Mesh,
    world: Affine,
    matrix: [f32; 16],
    mirrored: bool,
) -> usize {
    let mut count = 0;
    let step = mesh.triangles().len().div_ceil(TRIANGLES).max(1);
    for triangle in mesh.triangles().iter().step_by(step) {
        let mut p = [[0.; 3]; 3];
        let mut valid = true;
        for (dst, index) in p.iter_mut().zip(triangle) {
            match mesh
                .vertices()
                .get(*index as usize)
                .and_then(|v| project(matrix, world.point(*v)))
            {
                Some(value) => *dst = value,
                None => {
                    valid = false;
                    break;
                }
            }
        }
        if !valid {
            continue;
        }
        let winding = edge(p[0], p[1], p[2][0], p[2][1]);
        if (if mirrored { -winding } else { winding }) <= 0.000001 {
            continue;
        }
        if mirrored {
            p.swap(1, 2);
        }
        count += 1;
        let depth = p.iter().map(|v| v[2]).fold(f32::NEG_INFINITY, f32::max);
        let range = |axis: usize| {
            let lo = p.iter().map(|v| v[axis]).fold(f32::INFINITY, f32::min);
            let hi = p.iter().map(|v| v[axis]).fold(f32::NEG_INFINITY, f32::max);
            let size = GRID[axis] as f32;
            (lo.mul_add(size, 0.).floor().clamp(0., size) as usize)
                ..(hi * size).ceil().clamp(0., size) as usize
        };
        for y in range(1) {
            for x in range(0) {
                // Only cells fully inside one triangle can act as occluders.
                let inside = (0..4).all(|corner| {
                    let px = (x + (corner & 1)) as f32 / GRID[0] as f32;
                    let py = (y + ((corner >> 1) & 1)) as f32 / GRID[1] as f32;
                    (0..3).all(|i| edge(p[i], p[(i + 1) % 3], px, py) > 0.000001)
                });
                if inside {
                    let cell = &mut grid[y * GRID[0] + x];
                    *cell = cell.min(depth);
                }
            }
        }
    }
    count
}

fn opaque(batch: &RenderBatch, mesh: &Mesh) -> bool {
    batch.mesh != gana_core::water_mesh_id()
        && batch
            .material
            .is_none_or(|m| m.base_color[3] == 1. && m.validate().is_ok())
        && (batch.material.is_some() || mesh.materials().iter().all(|m| m.base_color[3] == 1.))
}

fn hidden(bounds: Projected, grid: &[f32]) -> bool {
    // Objects touching the viewport boundary are retained conservatively.
    if bounds.min.iter().any(|v| *v <= 0.) || bounds.max.iter().any(|v| *v >= 1.) {
        return false;
    }
    let start: [usize; 2] =
        std::array::from_fn(|i| (bounds.min[i] * GRID[i] as f32).floor() as usize);
    let end: [usize; 2] = std::array::from_fn(|i| {
        ((bounds.max[i] * GRID[i] as f32).floor() as usize + 1).min(GRID[i])
    });
    (start[1]..end[1])
        .all(|y| (start[0]..end[0]).all(|x| grid[y * GRID[0] + x] + DEPTH_BIAS < bounds.near))
}

pub(crate) fn filter(
    scene: &Scene,
    batches: &mut Vec<RenderBatch>,
    matrix: [f32; 16],
) -> SceneOcclusionStats {
    let mut stats = SceneOcclusionStats::default();
    if batches.iter().map(|b| b.instances.len()).sum::<usize>() < MIN_INSTANCES
        || !matrix.iter().all(|v| v.is_finite())
    {
        return stats;
    }
    let meshes: HashMap<_, _> = scene
        .assets
        .iter()
        .map(|a| (a.id, a.mesh.as_ref()))
        .collect();
    let mut candidates: Vec<(f32, usize, usize)> = Vec::with_capacity(OCCLUDERS);
    let mut projections = Vec::with_capacity(batches.len());
    for (bi, batch) in batches.iter().enumerate() {
        let Some(mesh) = meshes.get(&batch.mesh).filter(|mesh| opaque(batch, mesh)) else {
            projections.push(None);
            continue;
        };
        let projected: Vec<_> = batch
            .instances
            .iter()
            .map(|instance| projected_bounds(mesh, instance.world, matrix))
            .collect();
        // Base color textures can contain alpha. Never use them as occluders.
        if !mesh.material_textures().iter().any(Option::is_some) {
            for (ii, bounds) in projected.iter().enumerate() {
                if let Some(bounds) = bounds {
                    let area = bounds.area();
                    if area < 0.04 {
                        continue;
                    }
                    if candidates.len() < OCCLUDERS {
                        candidates.push((area, bi, ii));
                    } else if let Some((index, smallest)) = candidates
                        .iter()
                        .enumerate()
                        .min_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
                    {
                        if area > smallest.0 {
                            candidates[index] = (area, bi, ii);
                        }
                    }
                }
            }
        }
        projections.push(Some(projected));
    }
    let mut grid = vec![f32::INFINITY; GRID[0] * GRID[1]];
    for (_, bi, ii) in candidates.into_iter().take(OCCLUDERS) {
        let batch = &batches[bi];
        let mesh = meshes[&batch.mesh];
        let count = rasterize(
            &mut grid,
            mesh,
            batch.instances[ii].world,
            matrix,
            batch.mirrored,
        );
        if count > 0 {
            stats.occluders += 1;
            stats.triangles += count;
        }
    }
    if stats.occluders == 0 {
        return stats;
    }
    for (batch, projected) in batches.iter_mut().zip(projections) {
        let Some(projected) = projected else {
            continue;
        };
        let mut projected = projected.into_iter();
        batch.instances.retain(|_| {
            stats.tested += 1;
            let culled = projected.next().flatten().is_some_and(|b| hidden(b, &grid));
            if culled {
                stats.culled += 1;
            }
            !culled
        });
    }
    batches.retain(|b| !b.instances.is_empty());
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderInstance;
    use gana_core::{Material, MeshAsset, Texture};

    const IDENTITY: [f32; 16] = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];

    fn wall() -> Mesh {
        Mesh::new(
            vec![
                [-0.9, -0.9, -0.5],
                [0.9, -0.9, -0.5],
                [0.9, 0.9, -0.5],
                [-0.9, 0.9, -0.5],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
        .unwrap()
    }

    fn fixture(wall: Mesh) -> (Scene, Vec<RenderBatch>) {
        let mut scene = Scene::default();
        let wall = scene
            .add_asset(MeshAsset::new("wall".into(), wall).unwrap())
            .unwrap();
        let small = Mesh::new(
            vec![[-0.02, -0.02, 0.], [0.02, -0.02, 0.], [0., 0.02, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let small = scene
            .add_asset(MeshAsset::new("small".into(), small).unwrap())
            .unwrap();
        let instances = (0..40)
            .map(|object| RenderInstance {
                object,
                world: Affine {
                    translation: [0.45, -0.35, 0.5],
                    ..Default::default()
                },
            })
            .collect();
        (
            scene,
            vec![
                RenderBatch {
                    mesh: wall,
                    material: None,
                    mirrored: false,
                    instances: vec![RenderInstance {
                        object: 100,
                        world: Affine::default(),
                    }],
                },
                RenderBatch {
                    mesh: small,
                    material: None,
                    mirrored: false,
                    instances,
                },
            ],
        )
    }

    #[test]
    fn hides_only_geometry_behind_fully_covered_cells() {
        let (scene, mut batches) = fixture(wall());
        let mut front = batches[1].instances[0];
        front.world.translation[2] = -0.8;
        front.object = 101;
        batches[1].instances.push(front);
        let mut crossing = front;
        crossing.object = 102;
        crossing.world.translation[2] = -1.;
        batches[1].instances.push(crossing);
        let mut outside = front;
        outside.object = 103;
        outside.world.translation = [0.99, 0., 0.5];
        batches[1].instances.push(outside);
        let stats = filter(&scene, &mut batches, IDENTITY);
        assert_eq!(stats.culled, 40);
        assert_eq!(stats.occluders, 1);
        assert_eq!(
            batches[1]
                .instances
                .iter()
                .map(|i| i.object)
                .collect::<Vec<_>>(),
            vec![101, 102, 103]
        );
    }

    #[test]
    fn transparent_and_textured_surfaces_never_occlude() {
        let (scene, mut batches) = fixture(wall());
        batches[0].material = Some(Material {
            base_color: [1., 1., 1., 0.5],
            ..Default::default()
        });
        assert_eq!(filter(&scene, &mut batches, IDENTITY).culled, 0);
        let textured = wall()
            .with_materials(vec![Material::default()], vec![0, 0])
            .unwrap()
            .with_textures(
                vec![[0.; 2]; 4],
                vec![Texture::new(1, 1, vec![255, 255, 255, 0]).unwrap()],
                vec![Some(0)],
            )
            .unwrap();
        let (scene, mut batches) = fixture(textured);
        assert_eq!(filter(&scene, &mut batches, IDENTITY).culled, 0);
    }

    #[test]
    fn mirrored_winding_and_invalid_projection_are_conservative() {
        let (scene, mut batches) = fixture(wall());
        batches[0].instances[0].world.basis[0][0] = -1.;
        assert_eq!(filter(&scene, &mut batches, IDENTITY).culled, 0);
        batches[0].mirrored = true;
        // Mirror the targets as well to put them behind the reflected wall.
        for instance in &mut batches[1].instances {
            instance.world.translation[0] = -0.45;
        }
        assert_eq!(filter(&scene, &mut batches, [f32::NAN; 16]).culled, 0);
        assert_eq!(filter(&scene, &mut batches, IDENTITY).culled, 40);
    }

    #[test]
    fn perspective_bounds_contain_interior_points_and_reject_clip_crossings() {
        let perspective = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., -1.002002, -1., 0., 0., -0.2002002, 0.,
        ];
        let mesh = wall();
        let world = Affine {
            basis: [[0.8, 0.1, 0.2], [0.2, 0.9, -0.1], [0., 0., 1.]],
            translation: [0.1, -0.1, -3.],
        };
        let bounds = projected_bounds(&mesh, world, perspective).unwrap();
        for x in 0..=10 {
            for y in 0..=10 {
                let p = world.point([-0.9 + x as f32 * 0.18, -0.9 + y as f32 * 0.18, -0.5]);
                let p = project(perspective, p).unwrap();
                assert!(p[0] >= bounds.min[0] - 1e-6 && p[0] <= bounds.max[0] + 1e-6);
                assert!(p[1] >= bounds.min[1] - 1e-6 && p[1] <= bounds.max[1] + 1e-6);
                assert!(p[2] >= bounds.near - 1e-6);
            }
        }
        let crossing = Affine {
            translation: [0., 0., 0.5],
            ..Default::default()
        };
        assert!(projected_bounds(&mesh, crossing, perspective).is_none());
    }

    fn reference_bounds(mesh: &Mesh, world: Affine, matrix: [f32; 16]) -> Option<Projected> {
        let bounds = mesh.bounds();
        let mut result = Projected {
            min: [f32::INFINITY; 2],
            max: [f32::NEG_INFINITY; 2],
            near: f32::INFINITY,
        };
        for i in 0..8 {
            let p = world.point(std::array::from_fn(|axis| bounds[(i >> axis) & 1][axis]));
            let p = project(matrix, p)?;
            for (axis, value) in p.iter().take(2).enumerate() {
                result.min[axis] = result.min[axis].min(*value);
                result.max[axis] = result.max[axis].max(*value);
            }
            result.near = result.near.min(p[2]);
        }
        Some(result)
    }

    fn volume() -> Mesh {
        Mesh::new(
            vec![
                [-0.9, -0.9, -0.5],
                [0.9, -0.9, -0.5],
                [0., 0.9, -0.5],
                [0., 0., 0.5],
            ],
            vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        )
        .unwrap()
    }

    #[test]
    fn clip_edge_projection_encloses_reference_corners() {
        let mesh = volume();
        let matrix = [
            1.2, 0., 0., 0., 0., 1.4, 0., 0., 0., 0., -1.002002, -1., 0., 0., -0.2002002, 0.,
        ];
        for i in 0..10_000 {
            let t = i as f32 * 0.017;
            let world = Affine {
                basis: [
                    [t.cos(), t.sin(), 0.2],
                    [-0.3, 1. + t.sin(), 0.1],
                    [0.1, 0., 0.5 + t.cos()],
                ],
                translation: [t.sin() * 3., t.cos(), -0.5 - (t * 0.3).abs()],
            };
            if let Some(actual) = projected_bounds(&mesh, world, matrix) {
                let expected = reference_bounds(&mesh, world, matrix).unwrap();
                for axis in 0..2 {
                    assert!(actual.min[axis] <= expected.min[axis]);
                    assert!(actual.max[axis] >= expected.max[axis]);
                }
                assert!(actual.near <= expected.near);
            }
        }
    }

    #[test]
    #[ignore = "manual release projection benchmark"]
    fn benchmark_projection_methods() {
        let mesh = volume();
        let worlds: Vec<_> = (0..100_000)
            .map(|i| Affine {
                translation: [(i % 100) as f32 * 0.001, 0., 0.],
                ..Default::default()
            })
            .collect();
        for (name, project_bounds) in [
            (
                "reference",
                reference_bounds as fn(&Mesh, Affine, [f32; 16]) -> Option<Projected>,
            ),
            ("clip edges", projected_bounds),
        ] {
            let start = std::time::Instant::now();
            for world in &worlds {
                std::hint::black_box(project_bounds(
                    &mesh,
                    std::hint::black_box(*world),
                    IDENTITY,
                ));
            }
            eprintln!("{name}, 100000 projections {:?}", start.elapsed());
        }
    }

    #[test]
    #[ignore = "manual release visibility benchmark"]
    fn benchmark_dense_visibility() {
        let (scene, batches) = fixture(wall());
        let mut dense = batches;
        let template = dense[1].instances[0];
        dense[1].instances = (0..100_000)
            .map(|object| RenderInstance { object, ..template })
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let mut frame = dense.clone();
            let stats = filter(&scene, &mut frame, IDENTITY);
            assert_eq!(stats.culled, 100_000);
            std::hint::black_box(stats);
        }
        eprintln!(
            "100000 instances, mean including batch clone {:?}",
            start.elapsed() / 10
        );
    }
}
