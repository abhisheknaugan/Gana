use crate::SkinnedVertices;
use gana_core::{Affine, MorphTarget, SkinWeights};

/// Apply blend shapes in bind space before skeletal deformation.
pub fn morph_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    targets: &[MorphTarget],
    weights: &[f32],
) -> Result<SkinnedVertices, String> {
    validate_morph_inputs(positions, normals, targets, weights)?;
    let mut result = SkinnedVertices {
        positions: positions.to_vec(),
        normals: normals.to_vec(),
    };
    for (target, &weight) in targets.iter().zip(weights) {
        if weight == 0. {
            continue;
        }
        for delta in target.deltas() {
            for axis in 0..3 {
                result.positions[delta.vertex][axis] += delta.position[axis] * weight;
                result.normals[delta.vertex][axis] += delta.normal[axis] * weight;
            }
        }
    }
    for normal in &mut result.normals {
        let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
        if !length.is_finite() {
            return Err("Morph normal overflow".into());
        }
        if length > 1e-8 {
            *normal = normal.map(|v| v / length);
        }
    }
    if !result.positions.iter().flatten().all(|v| v.is_finite()) {
        return Err("Morph position overflow".into());
    }
    Ok(result)
}

fn validate_morph_inputs(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    targets: &[MorphTarget],
    weights: &[f32],
) -> Result<(), String> {
    if positions.len() != normals.len()
        || targets.len() != weights.len()
        || targets.len() > 128
        || !positions
            .iter()
            .chain(normals)
            .flatten()
            .chain(weights)
            .all(|v| v.is_finite())
        || targets.iter().any(|t| t.vertex_count() != positions.len())
    {
        return Err("Invalid morph input".into());
    }
    Ok(())
}

/// Apply bind-space morphs before skinning into skeleton space.
pub fn morph_and_skin_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    targets: &[MorphTarget],
    morph_weights: &[f32],
    skin_weights: &[SkinWeights],
    matrices: &[Affine],
) -> Result<SkinnedVertices, String> {
    if morph_weights.iter().all(|&weight| weight == 0.) {
        validate_morph_inputs(positions, normals, targets, morph_weights)?;
        return crate::skinning::skin_normalized_vertices(
            positions,
            normals,
            skin_weights,
            matrices,
        );
    }
    // Sparse facial targets can be applied as skinning visits each vertex.
    // Dense targets keep the sequential array path to avoid sorting overhead.
    let active_deltas = targets
        .iter()
        .zip(morph_weights)
        .filter(|(_, weight)| **weight != 0.)
        .fold(0usize, |n, (target, _)| {
            n.saturating_add(target.deltas().len())
        });
    if active_deltas <= positions.len() / 8 {
        validate_morph_inputs(positions, normals, targets, morph_weights)?;
        let mut deltas = Vec::with_capacity(active_deltas);
        for (target, &weight) in targets.iter().zip(morph_weights) {
            if weight != 0. {
                deltas.extend(target.deltas().iter().map(|delta| (weight, delta)));
            }
        }
        // Stable sorting preserves target order for overlapping vertex deltas.
        deltas.sort_by_key(|(_, delta)| delta.vertex);
        return crate::skinning::skin_sparse_morphed_vertices(
            positions,
            normals,
            skin_weights,
            matrices,
            &deltas,
        );
    }
    let morphed = morph_vertices(positions, normals, targets, morph_weights)?;
    crate::skin_vertices(&morphed.positions, &morphed.normals, skin_weights, matrices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::MorphDelta;

    #[test]
    fn inactive_morphs_match_the_two_stage_reference() {
        let positions = [[1., 2., 3.], [-1., 0., 2.], [0.; 3]];
        let normals = [[2., 3., 1.], [0.; 3], [0., 1e-10, 0.]];
        let target = MorphTarget::new(
            "shape".into(),
            3,
            vec![MorphDelta {
                vertex: 0,
                position: [1., 0., 0.],
                normal: [0., 1., 0.],
            }],
        )
        .unwrap();
        let skin = SkinWeights::new([0, 1, 0, 0], [1., 2., 0., 0.], 2).unwrap();
        let matrices = [
            Affine::default(),
            Affine {
                basis: [[2., 0., 0.], [0., 1., 0.], [0., 0., 0.5]],
                translation: [3., 0., 0.],
            },
        ];
        let targets = [target];
        let morphed = morph_vertices(&positions, &normals, &targets, &[0.]).unwrap();
        let expected =
            crate::skin_vertices(&morphed.positions, &morphed.normals, &[skin; 3], &matrices)
                .unwrap();
        assert_eq!(
            morph_and_skin_vertices(&positions, &normals, &targets, &[0.], &[skin; 3], &matrices)
                .unwrap(),
            expected
        );
        assert!(morph_and_skin_vertices(
            &positions,
            &normals,
            &targets,
            &[],
            &[skin; 3],
            &matrices
        )
        .is_err());
    }

    #[test]
    fn sparse_overlapping_morphs_match_the_two_stage_reference() {
        let positions = vec![[1., 2., 3.]; 64];
        let normals = vec![[0., 2., 1.]; 64];
        let targets: Vec<_> = (0..3)
            .map(|i| {
                MorphTarget::new(
                    format!("shape {i}"),
                    64,
                    vec![
                        MorphDelta {
                            vertex: 4,
                            position: [i as f32, 0.3, 0.],
                            normal: [0.1, i as f32, 0.],
                        },
                        MorphDelta {
                            vertex: i,
                            position: [0., 0., 0.2],
                            normal: [0., 0., 0.3],
                        },
                    ],
                )
                .unwrap()
            })
            .collect();
        let weights = [0.4, -0.7, 0.2];
        let skin = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap();
        let matrices = [Affine::default()];
        let morphed = morph_vertices(&positions, &normals, &targets, &weights).unwrap();
        let expected =
            crate::skin_vertices(&morphed.positions, &morphed.normals, &[skin; 64], &matrices)
                .unwrap();
        let actual = morph_and_skin_vertices(
            &positions,
            &normals,
            &targets,
            &weights,
            &[skin; 64],
            &matrices,
        )
        .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    #[ignore = "manual sparse morph skinning benchmark"]
    fn benchmark_sparse_morph_skinning() {
        use std::{hint::black_box, time::Instant};
        let positions = vec![[1., 2., 3.]; 100_000];
        let normals = vec![[0., 1., 0.]; positions.len()];
        let skin = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap();
        let weights = vec![skin; positions.len()];
        let targets = [MorphTarget::new(
            "smile".into(),
            positions.len(),
            (0..1000)
                .map(|i| MorphDelta {
                    vertex: i * 10,
                    position: [0.1, 0., 0.],
                    normal: [0.01, 0., 0.],
                })
                .collect(),
        )
        .unwrap()];
        let matrices = [Affine::default()];
        let start = Instant::now();
        for _ in 0..5 {
            let m = morph_vertices(black_box(&positions), &normals, &targets, &[0.5]).unwrap();
            black_box(crate::skin_vertices(&m.positions, &m.normals, &weights, &matrices).unwrap());
        }
        let reference = start.elapsed();
        let start = Instant::now();
        for _ in 0..5 {
            black_box(
                morph_and_skin_vertices(
                    black_box(&positions),
                    &normals,
                    &targets,
                    &[0.5],
                    &weights,
                    &matrices,
                )
                .unwrap(),
            );
        }
        eprintln!(
            "100k vertices, 1k deltas, five poses: two-stage {reference:?}, sparse {:?}",
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "manual inactive morph skinning benchmark"]
    fn benchmark_inactive_morph_skinning() {
        use std::{hint::black_box, time::Instant};
        let positions = vec![[1., 2., 3.]; 100_000];
        let normals = vec![[0., 1., 0.]; positions.len()];
        let skin = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap();
        let weights = vec![skin; positions.len()];
        let matrices = [Affine::default()];
        let start = Instant::now();
        for _ in 0..5 {
            let m = morph_vertices(black_box(&positions), &normals, &[], &[]).unwrap();
            black_box(crate::skin_vertices(&m.positions, &m.normals, &weights, &matrices).unwrap());
        }
        let reference = start.elapsed();
        let start = Instant::now();
        for _ in 0..5 {
            black_box(
                morph_and_skin_vertices(
                    black_box(&positions),
                    &normals,
                    &[],
                    &[],
                    &weights,
                    &matrices,
                )
                .unwrap(),
            );
        }
        eprintln!(
            "100k vertices, five poses: two-stage {reference:?}, fused {:?}",
            start.elapsed()
        );
    }
    #[test]
    fn morphs_are_transformed_by_skinning() {
        let target = MorphTarget::new(
            "stretch".into(),
            1,
            vec![MorphDelta {
                vertex: 0,
                position: [1., 0., 0.],
                normal: [0.; 3],
            }],
        )
        .unwrap();
        let skin = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap();
        let matrix = Affine {
            basis: [[2., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation: [3., 0., 0.],
        };
        let result = morph_and_skin_vertices(
            &[[1., 0., 0.]],
            &[[0., 1., 0.]],
            &[target],
            &[0.5],
            &[skin],
            &[matrix],
        )
        .unwrap();
        assert_eq!(result.positions, [[6., 0., 0.]]);
        assert_eq!(result.normals, [[0., 1., 0.]]);
    }
    #[test]
    fn sparse_shapes_accumulate_and_normalize() {
        let shape = MorphTarget::new(
            "smile".into(),
            2,
            vec![MorphDelta {
                vertex: 1,
                position: [0., 2., 0.],
                normal: [1., 0., 0.],
            }],
        )
        .unwrap();
        let out = morph_vertices(&[[0.; 3]; 2], &[[0., 1., 0.]; 2], &[shape], &[0.5]).unwrap();
        assert_eq!(out.positions[0], [0.; 3]);
        assert_eq!(out.positions[1], [0., 1., 0.]);
        assert!((out.normals[1][0] - 0.4472136).abs() < 1e-5);
    }
}
