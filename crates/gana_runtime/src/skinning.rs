use gana_core::{Affine, SkinWeights};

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
    skin_vertices_impl(positions, normals, weights, matrices, false)
}

/// Skin the bind pose with the same input normalization used by morphing.
pub(crate) fn skin_normalized_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
) -> Result<SkinnedVertices, String> {
    skin_vertices_impl(positions, normals, weights, matrices, true)
}

fn skin_vertices_impl(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    weights: &[SkinWeights],
    matrices: &[Affine],
    normalize_input: bool,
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
    for ((position, normal), influences) in positions.iter().zip(normals).zip(weights) {
        let mut normal = *normal;
        if normalize_input {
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
        for (joint, weight) in influences.influences() {
            let point = matrices
                .get(joint)
                .ok_or("Skin joint out of range")?
                .point(*position);
            let direction = normal_matrices[joint].vector(normal);
            for i in 0..3 {
                p[i] += point[i] * weight;
                n[i] += direction[i] * weight;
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
