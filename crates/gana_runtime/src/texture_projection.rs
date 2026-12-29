//! Projected texture footprint estimates for static scene batches.
use crate::RenderBatch;
use gana_core::{Affine, Mesh, Scene};
use std::collections::BTreeMap;

/// Per-mesh projected pixel size of one UV tile. The maximum over all
/// instances favors detail for nearby views. Global UV spans are a heuristic
/// and can miss locally dense UV islands.
#[derive(Default)]
pub struct TextureProjection {
    uv_spans: BTreeMap<u64, [f32; 2]>,
    pixels: BTreeMap<u64, [f32; 2]>,
}

impl TextureProjection {
    pub fn update(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        matrix: [f32; 16],
        viewport: [u32; 2],
    ) -> Result<(), String> {
        if viewport.contains(&0) || !matrix.iter().all(|v| v.is_finite()) {
            return Err("Invalid texture projection viewport or matrix".into());
        }
        let mut pixels = BTreeMap::<u64, [f32; 2]>::new();
        let assets: BTreeMap<_, _> = scene
            .assets
            .iter()
            .map(|asset| (asset.id, &asset.mesh))
            .collect();
        for batch in batches {
            let mesh = assets
                .get(&batch.mesh)
                .ok_or("Missing texture projection mesh")?;
            let span = *self
                .uv_spans
                .entry(batch.mesh)
                .or_insert_with(|| uv_span(mesh));
            for instance in &batch.instances {
                let extent = projected_extent(mesh.bounds(), instance.world, matrix, viewport);
                // Use the larger screen axis for both UV axes to account for
                // rotated UVs without selecting an unnecessarily coarse mip.
                let size = extent[0].max(extent[1]);
                let tile: [f32; 2] = std::array::from_fn(|axis| {
                    if span[axis] <= 1e-6 {
                        viewport[0].max(viewport[1]) as f32
                    } else {
                        (size / span[axis]).max(1.)
                    }
                });
                let entry = pixels.entry(batch.mesh).or_insert([1.; 2]);
                for axis in 0..2 {
                    entry[axis] = entry[axis].max(tile[axis]);
                }
            }
        }
        self.uv_spans.retain(|id, _| pixels.contains_key(id));
        self.pixels = pixels;
        Ok(())
    }

    pub fn pixels(&self, mesh: u64) -> Option<[f32; 2]> {
        self.pixels.get(&mesh).copied()
    }

    /// Estimate local UV gradients per triangle. When the triangle budget is
    /// exhausted, request full detail for the remaining meshes.
    pub fn update_detailed(
        &mut self,
        scene: &Scene,
        batches: &[RenderBatch],
        matrix: [f32; 16],
        viewport: [u32; 2],
        max_triangles: usize,
    ) -> Result<(), String> {
        self.update_detailed_batches(scene, batches.iter(), matrix, viewport, max_triangles)
    }

    /// Project both passes while charging each mesh instance only once. A mixed
    /// material instance can appear in both opaque and transparent passes.
    pub fn update_ordered_detailed(
        &mut self,
        scene: &Scene,
        plan: &crate::RenderPassPlan,
        matrix: [f32; 16],
        viewport: [u32; 2],
        max_triangles: usize,
    ) -> Result<(), String> {
        self.update_detailed_batches(scene, plan.batches(), matrix, viewport, max_triangles)
    }

    fn update_detailed_batches<'a>(
        &mut self,
        scene: &Scene,
        batches: impl Iterator<Item = &'a RenderBatch>,
        matrix: [f32; 16],
        viewport: [u32; 2],
        max_triangles: usize,
    ) -> Result<(), String> {
        if viewport.contains(&0) || !matrix.iter().all(|v| v.is_finite()) {
            return Err("Invalid texture projection viewport or matrix".into());
        }
        let assets: BTreeMap<_, _> = scene.assets.iter().map(|a| (a.id, &a.mesh)).collect();
        let mut pixels = BTreeMap::<u64, [f32; 2]>::new();
        let mut remaining = max_triangles;
        let mut seen = std::collections::HashSet::new();
        let full = full_detail(viewport);
        for batch in batches {
            let mesh = assets
                .get(&batch.mesh)
                .ok_or("Missing texture projection mesh")?;
            let entry = pixels.entry(batch.mesh).or_insert([1.; 2]);
            for instance in &batch.instances {
                let transform = (
                    instance.world.basis.map(|column| column.map(f32::to_bits)),
                    instance.world.translation.map(f32::to_bits),
                );
                if !seen.insert((batch.mesh, instance.object, transform)) {
                    continue;
                }
                if *entry == full {
                    break;
                }
                if mesh.triangles().len() > remaining || mesh.texcoords().is_empty() {
                    *entry = full;
                    break;
                }
                remaining -= mesh.triangles().len();
                for triangle in mesh.triangles() {
                    let points = triangle.map(|i| {
                        screen_point(
                            instance.world.point(mesh.vertices()[i as usize]),
                            matrix,
                            viewport,
                        )
                    });
                    let [Some(a), Some(b), Some(c)] = points else {
                        *entry = full;
                        break;
                    };
                    let uv = triangle.map(|i| mesh.texcoords()[i as usize]);
                    let estimate = triangle_tile_pixels([a, b, c], uv, full);
                    for axis in 0..2 {
                        entry[axis] = entry[axis].max(estimate[axis]);
                    }
                }
            }
        }
        self.pixels = pixels;
        Ok(())
    }
}

fn full_detail(viewport: [u32; 2]) -> [f32; 2] {
    [viewport[0]
        .max(viewport[1])
        .max(gana_core::MAX_TEXTURE_SIDE) as f32; 2]
}

// Screen XY and reciprocal clip W. Near-plane crossings use full detail.
pub(crate) fn screen_point(
    point: [f32; 3],
    matrix: [f32; 16],
    viewport: [u32; 2],
) -> Option<[f32; 3]> {
    let clip: [f32; 4] = std::array::from_fn(|row| {
        matrix[row] * point[0]
            + matrix[4 + row] * point[1]
            + matrix[8 + row] * point[2]
            + matrix[12 + row]
    });
    if !clip.iter().all(|v| v.is_finite()) || clip[3] <= 1e-5 || clip[2] < -clip[3] {
        return None;
    }
    let inv_w = 1. / clip[3];
    Some([
        (clip[0] * inv_w + 1.) * 0.5 * viewport[0] as f32,
        (clip[1] * inv_w + 1.) * 0.5 * viewport[1] as f32,
        inv_w,
    ])
}

fn triangle_tile_pixels(points: [[f32; 3]; 3], uv: [[f32; 2]; 3], full: [f32; 2]) -> [f32; 2] {
    let [a, b, c] = points;
    let (dx1, dy1, dx2, dy2) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
    let det = dx1 * dy2 - dx2 * dy1;
    if !det.is_finite() || det.abs() < 1e-5 {
        return full;
    }
    // Perspective variation increases the estimate to favor finer mips.
    let max_w = points.iter().map(|p| p[2]).fold(0., f32::max);
    let min_w = points.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
    let perspective = max_w / min_w;
    std::array::from_fn(|axis| {
        let (u1, u2) = (uv[1][axis] - uv[0][axis], uv[2][axis] - uv[0][axis]);
        let dx = (u1 * dy2 - u2 * dy1) / det;
        let dy = (dx1 * u2 - dx2 * u1) / det;
        let gradient = dx.hypot(dy);
        if !gradient.is_finite() || gradient < 1e-8 {
            full[axis]
        } else {
            (perspective / gradient).clamp(1., full[axis])
        }
    })
}

fn uv_span(mesh: &Mesh) -> [f32; 2] {
    if mesh.texcoords().is_empty() {
        return [0.; 2];
    }
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for uv in mesh.texcoords() {
        for axis in 0..2 {
            min[axis] = min[axis].min(uv[axis]);
            max[axis] = max[axis].max(uv[axis]);
        }
    }
    std::array::from_fn(|axis| (max[axis] - min[axis]).max(0.))
}

fn projected_extent(
    bounds: [[f32; 3]; 2],
    world: Affine,
    matrix: [f32; 16],
    viewport: [u32; 2],
) -> [f32; 2] {
    let full = viewport.map(|v| v as f32);
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for corner in 0..8 {
        let point = world.point(std::array::from_fn(|axis| {
            bounds[(corner >> axis) & 1][axis]
        }));
        let clip: [f32; 4] = std::array::from_fn(|row| {
            matrix[row] * point[0]
                + matrix[4 + row] * point[1]
                + matrix[8 + row] * point[2]
                + matrix[12 + row]
        });
        // Near-plane intersections need clipping to project accurately.
        // Full viewport coverage is a safe fallback.
        if !clip.iter().all(|v| v.is_finite()) || clip[3] <= 1e-5 || clip[2] < -clip[3] {
            return full;
        }
        for axis in 0..2 {
            let ndc = (clip[axis] / clip[3]).clamp(-1., 1.);
            min[axis] = min[axis].min(ndc);
            max[axis] = max[axis].max(ndc);
        }
    }
    std::array::from_fn(|axis| ((max[axis] - min[axis]) * 0.5 * full[axis]).max(1.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderInstance;
    use gana_core::{Material, MeshAsset, Texture};

    const IDENTITY: [f32; 16] = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];

    #[test]
    fn projection_accounts_for_uv_repeats_and_largest_instance() {
        let mesh = Mesh::new(
            vec![[-0.5, -0.5, 0.], [0.5, -0.5, 0.], [0., 0.5, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap()
        .with_textures(
            vec![[0., 0.], [2., 0.], [1., 1.]],
            vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
            vec![Some(0)],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("projection".into(), mesh).unwrap())
            .unwrap();
        let batch = RenderBatch {
            mesh: id,
            material: None,
            mirrored: false,
            instances: vec![
                RenderInstance {
                    object: 1,
                    world: Affine::default(),
                },
                RenderInstance {
                    object: 2,
                    world: Affine {
                        basis: [[0.5, 0., 0.], [0., 0.5, 0.], [0., 0., 0.5]],
                        ..Affine::default()
                    },
                },
            ],
        };
        let mut projection = TextureProjection::default();
        projection
            .update(&scene, &[batch], IDENTITY, [1000, 500])
            .unwrap();
        assert_eq!(projection.pixels(id), Some([250., 500.]));
        assert!(projection.update(&scene, &[], IDENTITY, [0, 500]).is_err());
        assert_eq!(projection.pixels(id), Some([250., 500.]));
        projection
            .update(&scene, &[], IDENTITY, [1000, 500])
            .unwrap();
        assert!(projection.pixels(id).is_none());
    }

    #[test]
    fn near_plane_crossings_use_full_viewport() {
        assert_eq!(
            projected_extent(
                [[-0.1, -0.1, -2.], [0.1, 0.1, 0.]],
                Affine::default(),
                IDENTITY,
                [800, 600]
            ),
            [800., 600.]
        );
    }

    #[test]
    fn detailed_projection_uses_local_gradients_and_respects_budget() {
        let points = [[0., 0., 1.], [100., 0., 1.], [0., 100., 1.]];
        let uv = [[0., 0.], [1., 0.], [0., 1.]];
        assert_eq!(triangle_tile_pixels(points, uv, [1024.; 2]), [100.; 2]);
        let small_island = [[0., 0.], [0.1, 0.], [0., 0.1]];
        let pixels = triangle_tile_pixels(points, small_island, [1024.; 2]);
        assert!(pixels.iter().all(|v| (*v - 1000.).abs() < 0.01));
        let mesh = Mesh::new(
            vec![[-0.5, -0.5, 0.], [0.5, -0.5, 0.], [0., 0.5, 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap()
        .with_textures(
            uv.to_vec(),
            vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
            vec![Some(0)],
        )
        .unwrap();
        let mut scene = Scene::default();
        let id = scene
            .add_asset(MeshAsset::new("detail".into(), mesh).unwrap())
            .unwrap();
        let batches = [RenderBatch {
            mesh: id,
            material: None,
            mirrored: false,
            instances: vec![RenderInstance {
                object: 1,
                world: Affine::default(),
            }],
        }];
        let mut projection = TextureProjection::default();
        projection
            .update_detailed(&scene, &batches, IDENTITY, [800, 600], 1)
            .unwrap();
        let estimate = projection.pixels(id).unwrap();
        assert!((estimate[0] - 332.8201).abs() < 0.01);
        assert!((estimate[1] - 300.).abs() < 0.01);
        let duplicate = || RenderBatch {
            mesh: id,
            material: None,
            mirrored: false,
            instances: batches[0].instances.clone(),
        };
        let mut plan = crate::RenderPassPlan {
            opaque: vec![duplicate()],
            transparent: vec![duplicate()],
        };
        projection
            .update_ordered_detailed(&scene, &plan, IDENTITY, [800, 600], 1)
            .unwrap();
        assert_eq!(projection.pixels(id), Some(estimate));
        plan.transparent[0].instances[0].world.translation[0] = 0.1;
        projection
            .update_ordered_detailed(&scene, &plan, IDENTITY, [800, 600], 1)
            .unwrap();
        assert_eq!(projection.pixels(id), Some([1024.; 2]));
        projection
            .update_detailed(&scene, &batches, IDENTITY, [800, 600], 0)
            .unwrap();
        assert_eq!(projection.pixels(id), Some([1024.; 2]));
    }
}
