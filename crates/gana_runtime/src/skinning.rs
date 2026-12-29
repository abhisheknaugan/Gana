use gana_core::{Affine, MorphDelta, SkinWeights};

#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedVertices {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

/// CPU reference skinning in skeleton space. Normals use inverse transpose matrices.
/// The caller can retain the source mesh and reuse the same pose for multiple meshes.
pub fn skin_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
) -> Result<SkinnedVertices, String> {
    skin_vertices_impl::<false, false, true>(positions, normals, weights, matrices, &[])
}

/// Skin the bind pose with the same input normalization used by morphing.
pub(crate) fn skin_normalized_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
) -> Result<SkinnedVertices, String> {
    skin_vertices_impl::<true, false, true>(positions, normals, weights, matrices, &[])
}

/// Apply sorted sparse morph deltas while traversing the bind vertices.
pub(crate) fn skin_sparse_morphed_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
    deltas: &[(f32, &MorphDelta)],
) -> Result<SkinnedVertices, String> {
    skin_vertices_impl::<true, true, true>(positions, normals, weights, matrices, deltas)
}

fn skin_vertices_impl<const NORMALIZE: bool, const SPARSE: bool, const RIGID: bool>(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
    deltas: &[(f32, &MorphDelta)],
) -> Result<SkinnedVertices, String> {
    if positions.len() != weights.len()
        || positions.len() != normals.len()
        || !positions
            .iter()
            .chain(normals)
            .flatten()
            .all(|v| v.is_finite())
    {
        return Err("Invalid skinning vertex data".into());
    }
    let normal_matrices = matrices
        .iter()
        .map(|m| m.normal_transform().ok_or("Singular skin matrix"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut output = SkinnedVertices {
        positions: Vec::with_capacity(positions.len()),
        normals: Vec::with_capacity(normals.len()),
    };
    let mut deltas = deltas.iter().peekable();
    for (index, ((position, normal), influences)) in
        positions.iter().zip(normals).zip(weights).enumerate()
    {
        let mut position = *position;
        let mut normal = *normal;
        if SPARSE {
            while deltas
                .peek()
                .is_some_and(|(_, delta)| delta.vertex == index)
            {
                let &(weight, delta) = deltas.next().unwrap();
                for axis in 0..3 {
                    position[axis] += delta.position[axis] * weight;
                    normal[axis] += delta.normal[axis] * weight;
                }
            }
            if !position.iter().all(|v| v.is_finite()) {
                return Err("Morph position overflow".into());
            }
        }
        if NORMALIZE {
            let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !length.is_finite() {
                return Err("Morph normal overflow".into());
            }
            if length > 1e-8 {
                normal = normal.map(|v| v / length);
            }
        }
        let mut p = [0.; 3];
        let mut n = [0.; 3];
        if let Some(joint) = if RIGID {
            influences.rigid_joint()
        } else {
            None
        } {
            let point = matrices
                .get(joint)
                .ok_or("Skin joint out of range")?
                .point(position);
            let direction = normal_matrices[joint].vector(normal);
            for i in 0..3 {
                p[i] += point[i];
                n[i] += direction[i];
            }
        } else {
            for (joint, weight) in influences.influences() {
                let point = matrices
                    .get(joint)
                    .ok_or("Skin joint out of range")?
                    .point(position);
                let direction = normal_matrices[joint].vector(normal);
                for i in 0..3 {
                    p[i] += point[i] * weight;
                    n[i] += direction[i] * weight;
                }
            }
        }
        let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !p.iter().chain(&n).all(|v| v.is_finite()) || !length.is_finite() {
            return Err("Skinning overflow".into());
        }
        if length > 1e-8 {
            n = n.map(|v| v / length);
        }
        output.positions.push(p);
        output.normals.push(n);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_fast_path_matches_weighted_skinning() {
        let rigid = SkinWeights::new([1, 0, 0, 0], [1., 0., 0., 0.], 2).unwrap();
        let shifted = SkinWeights::new([0, 1, 0, 0], [0., 1., 0., 0.], 2).unwrap();
        let blended = SkinWeights::new([0, 1, 0, 0], [1., 3., 0., 0.], 2).unwrap();
        assert_eq!(rigid.rigid_joint(), Some(1));
        assert_eq!(shifted.rigid_joint(), None);
        assert_eq!(blended.rigid_joint(), None);
        let positions = [[1., 2., 3.], [-2., 0., 4.], [0.; 3]];
        let normals = [[0., 1., 0.], [1., 0., 0.], [0., 0., 1.]];
        let matrices = [
            Affine::default(),
            Affine {
                basis: [[2., 0., 0.], [0., 1., 0.], [0., 0., 0.5]],
                translation: [3., -1., 2.],
            },
        ];
        let weights = [rigid, shifted, blended];
        assert_eq!(
            skin_vertices(&positions, &normals, &weights, &matrices).unwrap(),
            skin_vertices_impl::<false, false, false>(
                &positions,
                &normals,
                &weights,
                &matrices,
                &[]
            )
            .unwrap()
        );
        assert!(skin_vertices(
            &positions[..1],
            &normals[..1],
            &[rigid],
            &[Affine::default()]
        )
        .is_err());
    }

    #[test]
    #[ignore = "manual rigid skinning benchmark"]
    fn benchmark_rigid_skinning() {
        use std::{hint::black_box, time::Instant};
        let positions = vec![[1., 2., 3.]; 100_000];
        let normals = vec![[0., 1., 0.]; positions.len()];
        let rigid = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap();
        let weights = vec![rigid; positions.len()];
        let matrices = [Affine::default()];
        let start = Instant::now();
        for _ in 0..5 {
            black_box(
                skin_vertices_impl::<false, false, false>(
                    black_box(&positions),
                    &normals,
                    &weights,
                    &matrices,
                    &[],
                )
                .unwrap(),
            );
        }
        let general = start.elapsed();
        let start = Instant::now();
        for _ in 0..5 {
            black_box(skin_vertices(black_box(&positions), &normals, &weights, &matrices).unwrap());
        }
        eprintln!(
            "100k rigid vertices, five poses: general {general:?}, rigid {:?}",
            start.elapsed()
        );
    }
    #[test]
    fn weighted_skinning_and_normalization() {
        let matrices = [
            Affine::default(),
            Affine {
                translation: [4., 0., 0.],
                ..Default::default()
            },
        ];
        let w = SkinWeights::new([0, 1, 0, 0], [1., 3., 0., 0.], 2).unwrap();
        let result = skin_vertices(&[[1., 0., 0.]], &[[0., 2., 0.]], &[w], &matrices).unwrap();
        assert_eq!(result.positions, vec![[4., 0., 0.]]);
        assert_eq!(result.normals, vec![[0., 1., 0.]]);
    }
    #[test]
    fn rejects_mismatched_joint_palette() {
        let w = SkinWeights::new([2, 0, 0, 0], [1., 0., 0., 0.], 3).unwrap();
        assert!(skin_vertices(&[[0.; 3]], &[[0.; 3]], &[w], &[Affine::default()]).is_err());
    }
}
