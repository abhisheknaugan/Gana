use crate::{Affine, Transform};

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Affine {
    /// Convert to the editor's XYZ Euler/TRS representation. Reject shear and
    /// degenerate scales instead of silently changing the object's world pose.
    pub fn to_transform(self) -> Result<Transform, String> {
        if !self.matrix().iter().all(|v| v.is_finite()) {
            return Err("Transform contains non-finite values".into());
        }
        let mut scale = self.basis.map(|v| dot(v, v).sqrt());
        if scale.iter().any(|v| !v.is_finite() || *v < 1e-8) {
            return Err("Cannot preserve world transform with a zero or tiny scale".into());
        }
        let mut r = std::array::from_fn::<_, 3, _>(|i| self.basis[i].map(|v| v / scale[i]));
        if dot(r[0], r[1]).abs() > 2e-5
            || dot(r[0], r[2]).abs() > 2e-5
            || dot(r[1], r[2]).abs() > 2e-5
        {
            return Err("World transform requires shear; this scene stores position, rotation and scale only".into());
        }
        if dot(r[0], cross(r[1], r[2])) < 0. {
            // Put the reflection on the largest scale axis for numerical stability.
            let axis = (0..3)
                .max_by(|&a, &b| scale[a].total_cmp(&scale[b]))
                .unwrap();
            scale[axis] = -scale[axis];
            r[axis] = r[axis].map(|v| -v);
        }
        let cy = r[0][0].hypot(r[0][1]);
        let y = (-r[0][2]).atan2(cy);
        let (x, z) = if cy > 1e-6 {
            (r[1][2].atan2(r[2][2]), r[0][1].atan2(r[0][0]))
        } else {
            (0., (-r[1][0]).atan2(r[1][1]))
        };
        let result = Transform {
            position: self.translation,
            rotation: [x.to_degrees(), y.to_degrees(), z.to_degrees()],
            scale,
        };
        if !self.approximately_equals(Affine::from_transform(&result)) {
            return Err(
                "Transform cannot be represented accurately as position, rotation and scale".into(),
            );
        }
        Ok(result)
    }

    pub(crate) fn approximately_equals(self, other: Self) -> bool {
        self.basis
            .iter()
            .flatten()
            .chain(&self.translation)
            .zip(other.basis.iter().flatten().chain(&other.translation))
            .all(|(a, b)| {
                a.is_finite()
                    && b.is_finite()
                    && (a - b).abs() <= 3e-5 * (1. + a.abs().max(b.abs()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decomposes_rotations_reflections_and_gimbal_lock() {
        for rotation in [
            [20., 45., 10.],
            [35., 90., 15.],
            [35., -90., 15.],
            [-150., 89.99, 170.],
        ] {
            for scale in [[2., 3., 4.], [-2., 3., 4.], [-2., -3., 4.]] {
                let affine = Affine::from_transform(&Transform {
                    position: [2., -4., 8.],
                    rotation,
                    scale,
                });
                let recovered = Affine::from_transform(&affine.to_transform().unwrap());
                assert!(
                    affine.approximately_equals(recovered),
                    "{rotation:?} {scale:?}"
                );
            }
        }
    }

    #[test]
    fn rejects_shear_singular_and_nonfinite_transforms() {
        let mut a = Affine::default();
        a.basis[1][0] = 0.2;
        assert!(a.to_transform().is_err());
        a = Affine::default();
        a.basis[0] = [0.; 3];
        assert!(a.to_transform().is_err());
        a = Affine::default();
        a.translation[0] = f32::NAN;
        assert!(a.to_transform().is_err());
    }
}
