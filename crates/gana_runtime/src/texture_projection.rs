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
}
