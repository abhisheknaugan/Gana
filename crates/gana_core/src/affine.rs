use crate::Transform;

type Vec3 = [f32; 3];

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: Vec3, n: f32) -> Vec3 {
    [a[0] * n, a[1] * n, a[2] * n]
}
fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// An affine transform stored as three basis columns and a translation.
/// Composition preserves shear introduced by rotated, nonuniformly scaled parents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub basis: [Vec3; 3],
    pub translation: Vec3,
}

impl Default for Affine {
    fn default() -> Self {
        Self {
            basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation: [0.; 3],
        }
    }
}

impl Affine {
    pub fn from_transform(t: &Transform) -> Self {
        let [(sx, cx), (sy, cy), (sz, cz)] = t.rotation.map(|a| a.to_radians().sin_cos());
        let rotate = |v: Vec3| {
            let x = [v[0], cx * v[1] - sx * v[2], sx * v[1] + cx * v[2]];
            let y = [cy * x[0] + sy * x[2], x[1], -sy * x[0] + cy * x[2]];
            [cz * y[0] - sz * y[1], sz * y[0] + cz * y[1], y[2]]
        };
        Self {
            basis: [
                rotate([t.scale[0], 0., 0.]),
                rotate([0., t.scale[1], 0.]),
                rotate([0., 0., t.scale[2]]),
            ],
            translation: t.position,
        }
    }
    pub fn vector(self, v: Vec3) -> Vec3 {
        add(
            add(mul(self.basis[0], v[0]), mul(self.basis[1], v[1])),
            mul(self.basis[2], v[2]),
        )
    }
    pub fn point(self, v: Vec3) -> Vec3 {
        add(self.vector(v), self.translation)
    }
    /// Apply the child first, followed by this transform.
    pub fn compose(self, child: Self) -> Self {
        Self {
            basis: child.basis.map(|v| self.vector(v)),
            translation: self.point(child.translation),
        }
    }
    pub fn inverse(self) -> Option<Self> {
        let [a, b, c] = self.basis;
        let r = [cross(b, c), cross(c, a), cross(a, b)];
        let det = dot(a, r[0]);
        if !det.is_finite() || det.abs() < 1e-20 {
            return None;
        }
        let rows = r.map(|v| mul(v, 1. / det));
        let basis = std::array::from_fn(|i| [rows[0][i], rows[1][i], rows[2][i]]);
        let mut result = Self {
            basis,
            translation: [0.; 3],
        };
        result.translation = mul(result.vector(self.translation), -1.);
        if result
            .basis
            .iter()
            .flatten()
            .chain(&result.translation)
            .all(|v| v.is_finite())
        {
            Some(result)
        } else {
            None
        }
    }
    /// Inverse transpose for transforming surface normals under nonuniform scale.
    pub fn normal_transform(self) -> Option<Self> {
        let inverse = self.inverse()?;
        Some(Self {
            basis: std::array::from_fn(|i| {
                [
                    inverse.basis[0][i],
                    inverse.basis[1][i],
                    inverse.basis[2][i],
                ]
            }),
            translation: [0.; 3],
        })
    }
    pub fn matrix(self) -> [f32; 16] {
        let [a, b, c] = self.basis;
        let p = self.translation;
        [
            a[0], a[1], a[2], 0., b[0], b[1], b[2], 0., c[0], c[1], c[2], 0., p[0], p[1], p[2], 1.,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composed_inverse_handles_nonuniform_scale_and_rotation() {
        let a = Affine::from_transform(&Transform {
            position: [3., 4., 5.],
            rotation: [20., 45., 10.],
            scale: [2., 1., 3.],
        });
        let b = Affine::from_transform(&Transform {
            position: [1., 2., 3.],
            rotation: [0., 35., 0.],
            scale: [1., 2., 1.],
        });
        let world = a.compose(b);
        let p = [0.2, -0.8, 1.5];
        let recovered = world.inverse().unwrap().point(world.point(p));
        assert!(p.iter().zip(recovered).all(|(a, b)| (a - b).abs() < 0.0001));
    }
    #[test]
    fn normal_transform_preserves_perpendicularity() {
        let a = Affine::from_transform(&Transform {
            rotation: [15., 35., 5.],
            scale: [2., 1., 4.],
            ..Transform::default()
        });
        let tangent = a.vector([1., 1., 0.]);
        let normal = a.normal_transform().unwrap().vector([1., -1., 0.]);
        assert!(dot(tangent, normal).abs() < 0.0001);
    }
}
