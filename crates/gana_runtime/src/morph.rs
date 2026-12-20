use crate::SkinnedVertices;
use gana_core::MorphTarget;

/// Apply blend shapes in bind space before skeletal deformation.
pub fn morph_vertices(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    targets: &[MorphTarget],
    weights: &[f32],
) -> Result<SkinnedVertices, String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::MorphDelta;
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
