use crate::Affine;
use std::collections::HashSet;

/// Unit quaternion in xyzw order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation([f32; 4]);

impl Default for Rotation {
    fn default() -> Self {
        Self([0., 0., 0., 1.])
    }
}

impl Rotation {
    /// Construct a rotation from an axis scaled by its angle in radians.
    pub fn from_scaled_axis(axis: [f32; 3]) -> Result<Self, String> {
        let angle = axis
            .iter()
            .map(|&x| f64::from(x).powi(2))
            .sum::<f64>()
            .sqrt();
        if !angle.is_finite() || angle > 1e6 {
            return Err("Invalid rotation vector".into());
        }
        if angle == 0. {
            return Ok(Self::default());
        }
        let (sin, cos) = (angle * 0.5).sin_cos();
        Self::from_xyzw([
            (f64::from(axis[0]) * sin / angle) as f32,
            (f64::from(axis[1]) * sin / angle) as f32,
            (f64::from(axis[2]) * sin / angle) as f32,
            cos as f32,
        ])
    }

    /// Advance a world-space angular velocity over a time interval in seconds.
    pub fn advance_world(self, angular_velocity: [f32; 3], dt: f32) -> Result<Self, String> {
        if !dt.is_finite() || dt < 0. {
            return Err("Invalid rotation timestep".into());
        }
        let delta = Self::from_scaled_axis(angular_velocity.map(|v| v * dt))?;
        Ok(delta.compose(self))
    }

    /// Shortest rotation between two nonzero directions.
    pub fn between(a: [f32; 3], b: [f32; 3]) -> Result<Self, String> {
        let unit = |v: [f32; 3]| -> Result<[f32; 3], String> {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !n.is_finite() || n < 1e-8 {
                return Err("Invalid rotation direction".into());
            }
            Ok(v.map(|x| x / n))
        };
        let a = unit(a)?;
        let b = unit(b)?;
        let dot = a
            .iter()
            .zip(b)
            .map(|(x, y)| x * y)
            .sum::<f32>()
            .clamp(-1., 1.);
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        if dot < -0.999999 {
            let axis = (0..3)
                .min_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
                .unwrap();
            let mut helper = [0.; 3];
            helper[axis] = 1.;
            let [x, y, z] = unit(cross(a, helper))?;
            return Self::from_xyzw([x, y, z, 0.]);
        }
        let [x, y, z] = cross(a, b);
        Self::from_xyzw([x, y, z, 1. + dot])
    }
    pub fn from_xyzw(v: [f32; 4]) -> Result<Self, String> {
        let length = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        if !length.is_finite() || length < 1e-12 {
            return Err("Invalid quaternion".into());
        }
        Ok(Self(v.map(|x| (f64::from(x) / length) as f32)))
    }

    pub fn xyzw(self) -> [f32; 4] {
        self.0
    }

    pub fn inverse(self) -> Self {
        let [x, y, z, w] = self.0;
        Self([-x, -y, -z, w])
    }

    /// Apply the child rotation, followed by this rotation.
    pub fn compose(self, child: Self) -> Self {
        let [x, y, z, w] = self.0;
        let [a, b, c, d] = child.0;
        Self::from_xyzw([
            w * a + x * d + y * c - z * b,
            w * b - x * c + y * d + z * a,
            w * c + x * b - y * a + z * d,
            w * d - x * a - y * b - z * c,
        ])
        .unwrap_or(self)
    }

    /// Interpolate along the shortest arc. The weight is clamped to [0, 1].
    pub fn slerp(self, other: Self, weight: f32) -> Self {
        let t = if weight.is_finite() {
            weight.clamp(0., 1.)
        } else {
            0.
        };
        let a = self.0;
        let mut b = other.0;
        let mut dot = a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        if dot < 0. {
            b = b.map(|x| -x);
            dot = -dot;
        }
        let (wa, wb) = if dot > 0.9995 {
            (1. - t, t)
        } else {
            let angle = dot.clamp(-1., 1.).acos();
            (
                ((1. - t) * angle).sin() / angle.sin(),
                (t * angle).sin() / angle.sin(),
            )
        };
        Self::from_xyzw(std::array::from_fn(|i| a[i] * wa + b[i] * wb)).unwrap_or(self)
    }

    /// Rotate a vector by this unit quaternion.
    pub fn rotate_vector(self, vector: [f32; 3]) -> [f32; 3] {
        let basis = self.basis();
        std::array::from_fn(|row| (0..3).map(|col| basis[col][row] * vector[col]).sum())
    }

    fn basis(self) -> [[f32; 3]; 3] {
        let [x, y, z, w] = self.0;
        [
            [
                1. - 2. * (y * y + z * z),
                2. * (x * y + z * w),
                2. * (x * z - y * w),
            ],
            [
                2. * (x * y - z * w),
                1. - 2. * (x * x + z * z),
                2. * (y * z + x * w),
            ],
            [
                2. * (x * z + y * w),
                2. * (y * z - x * w),
                1. - 2. * (x * x + y * y),
            ],
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointPose {
    pub translation: [f32; 3],
    pub rotation: Rotation,
    pub scale: [f32; 3],
}

impl Default for JointPose {
    fn default() -> Self {
        Self {
            translation: [0.; 3],
            rotation: Rotation::default(),
            scale: [1.; 3],
        }
    }
}

impl JointPose {
    /// Decompose an affine transform into TRS, rejecting shear and singular axes.
    pub fn from_affine(m: Affine) -> Result<Self, String> {
        if !m.matrix().iter().all(|v| v.is_finite()) {
            return Err("Non-finite joint matrix".into());
        }
        let dot = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        let mut scale = m.basis.map(|v| dot(v, v).sqrt());
        if scale.iter().any(|v| !v.is_finite() || *v < 1e-8) {
            return Err("Singular joint matrix".into());
        }
        let mut b: [[f32; 3]; 3] = std::array::from_fn(|i| m.basis[i].map(|v| v / scale[i]));
        let cross = [
            b[1][1] * b[2][2] - b[1][2] * b[2][1],
            b[1][2] * b[2][0] - b[1][0] * b[2][2],
            b[1][0] * b[2][1] - b[1][1] * b[2][0],
        ];
        let det = dot(b[0], cross);
        if dot(b[0], b[1]).abs() > 1e-4
            || dot(b[0], b[2]).abs() > 1e-4
            || dot(b[1], b[2]).abs() > 1e-4
            || (det.abs() - 1.).abs() > 1e-4
        {
            return Err("Joint matrix contains shear".into());
        }
        if det < 0. {
            scale[0] = -scale[0];
            b[0] = b[0].map(|v| -v);
        }
        let trace = b[0][0] + b[1][1] + b[2][2];
        let q = if trace > 0. {
            let s = (trace + 1.).sqrt() * 2.;
            [
                (b[1][2] - b[2][1]) / s,
                (b[2][0] - b[0][2]) / s,
                (b[0][1] - b[1][0]) / s,
                s / 4.,
            ]
        } else {
            let i = (0..3).max_by(|&a, &c| b[a][a].total_cmp(&b[c][c])).unwrap();
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            let s = (1. + b[i][i] - b[j][j] - b[k][k]).sqrt() * 2.;
            let mut q = [0.; 4];
            q[i] = s / 4.;
            q[j] = (b[i][j] + b[j][i]) / s;
            q[k] = (b[i][k] + b[k][i]) / s;
            q[3] = (b[j][k] - b[k][j]) / s;
            q
        };
        Ok(Self {
            translation: m.translation,
            scale,
            rotation: Rotation::from_xyzw(q)?,
        })
    }

    pub fn validate(self) -> Result<(), String> {
        if !self
            .translation
            .iter()
            .chain(&self.scale)
            .all(|v| v.is_finite())
            || self.scale.iter().any(|v| v.abs() < 1e-8)
        {
            return Err("Invalid joint translation or scale".into());
        }
        Ok(())
    }

    pub fn affine(self) -> Affine {
        let basis = self.rotation.basis();
        Affine {
            basis: std::array::from_fn(|i| basis[i].map(|v| v * self.scale[i])),
            translation: self.translation,
        }
    }

    pub fn blend(self, other: Self, weight: f32) -> Self {
        let t = if weight.is_finite() {
            weight.clamp(0., 1.)
        } else {
            0.
        };
        let lerp = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] * (1. - t) + b[i] * t);
        Self {
            translation: lerp(self.translation, other.translation),
            rotation: self.rotation.slerp(other.rotation, t),
            scale: lerp(self.scale, other.scale),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    pub rest: JointPose,
}

/// Validated hierarchy with cached evaluation order and inverse bind transforms.
#[derive(Clone, Debug)]
pub struct Skeleton {
    joints: Vec<Joint>,
    order: Vec<usize>,
    inverse_bind: Vec<Affine>,
}

impl Skeleton {
    pub fn new(joints: Vec<Joint>) -> Result<Self, String> {
        if joints.is_empty() || joints.len() > 4096 {
            return Err("Skeleton must contain 1 to 4096 joints".into());
        }
        let n = joints.len();
        let mut names = HashSet::new();
        let mut children = vec![Vec::new(); n];
        let mut order = Vec::with_capacity(n);
        for (i, joint) in joints.iter().enumerate() {
            joint.rest.validate()?;
            if joint.name.is_empty() || !names.insert(joint.name.as_str()) {
                return Err("Joint names must be nonempty and unique".into());
            }
            match joint.parent {
                Some(p) if p < n && p != i => children[p].push(i),
                Some(_) => return Err("Invalid joint parent".into()),
                None => order.push(i),
            }
        }
        let mut cursor = 0;
        while cursor < order.len() {
            order.extend_from_slice(&children[order[cursor]]);
            cursor += 1;
        }
        if order.len() != n {
            return Err("Joint hierarchy contains a cycle".into());
        }
        let mut global = vec![Affine::default(); n];
        let mut inverse_bind = vec![Affine::default(); n];
        for &i in &order {
            let local = joints[i].rest.affine();
            global[i] = joints[i].parent.map_or(local, |p| global[p].compose(local));
            inverse_bind[i] = global[i].inverse().ok_or("Singular bind transform")?;
        }
        Ok(Self {
            joints,
            order,
            inverse_bind,
        })
    }

    /// Override bind inverses from an imported skin. These map mesh coordinates
    /// into each joint's bind space.
    pub fn with_inverse_bind(mut self, inverse_bind: Vec<Affine>) -> Result<Self, String> {
        if inverse_bind.len() != self.joints.len()
            || inverse_bind.iter().any(|m| m.inverse().is_none())
        {
            return Err("Invalid inverse bind transforms".into());
        }
        self.inverse_bind = inverse_bind;
        Ok(self)
    }

    pub fn inverse_bind(&self) -> &[Affine] {
        &self.inverse_bind
    }

    pub fn joints(&self) -> &[Joint] {
        &self.joints
    }
    pub fn rest_pose(&self) -> Vec<JointPose> {
        self.joints.iter().map(|j| j.rest).collect()
    }

    pub fn global_pose(&self, pose: &[JointPose]) -> Result<Vec<Affine>, String> {
        if pose.len() != self.joints.len() {
            return Err("Pose joint count mismatch".into());
        }
        let mut global = vec![Affine::default(); pose.len()];
        for &i in &self.order {
            pose[i].validate()?;
            let local = pose[i].affine();
            global[i] = self.joints[i]
                .parent
                .map_or(local, |p| global[p].compose(local));
            if !global[i].matrix().iter().all(|v| v.is_finite()) {
                return Err("Joint transform overflow".into());
            }
        }
        Ok(global)
    }

    /// Skinning matrices map bind-space vertices into the posed skeleton space.
    pub fn skin_matrices(&self, pose: &[JointPose]) -> Result<Vec<Affine>, String> {
        let global = self.global_pose(pose)?;
        let skin: Vec<_> = global
            .iter()
            .zip(&self.inverse_bind)
            .map(|(g, b)| g.compose(*b))
            .collect();
        if skin
            .iter()
            .any(|m| !m.matrix().iter().all(|v| v.is_finite()))
        {
            return Err("Skin transform overflow".into());
        }
        Ok(skin)
    }
}

/// Up to four normalized joint influences for one vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkinWeights {
    joints: [u16; 4],
    weights: [f32; 4],
}

impl SkinWeights {
    pub fn new(joints: [u16; 4], weights: [f32; 4], joint_count: usize) -> Result<Self, String> {
        if weights.iter().any(|w| !w.is_finite() || *w < 0.)
            || joints
                .iter()
                .zip(weights)
                .any(|(&j, w)| w > 0. && usize::from(j) >= joint_count)
        {
            return Err("Invalid skin influence".into());
        }
        let sum = weights.iter().map(|&w| f64::from(w)).sum::<f64>();
        if sum < 1e-12 {
            return Err("Skin weights must have positive sum".into());
        }
        Ok(Self {
            joints,
            weights: weights.map(|w| (f64::from(w) / sum) as f32),
        })
    }
    pub fn influences(self) -> impl Iterator<Item = (usize, f32)> {
        self.joints
            .into_iter()
            .zip(self.weights)
            .filter(|(_, w)| *w > 0.)
            .map(|(j, w)| (usize::from(j), w))
    }

    /// Return the joint for a rigid vertex with a single full-weight influence.
    pub fn rigid_joint(self) -> Option<usize> {
        (self.weights[0] == 1. && self.weights[1..].iter().all(|&w| w == 0.))
            .then_some(usize::from(self.joints[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_rotation_uses_world_axes_and_validates_inputs() {
        let x = Rotation::from_scaled_axis([std::f32::consts::FRAC_PI_2, 0., 0.]).unwrap();
        let pose = x
            .advance_world([0., 0., 1.], std::f32::consts::FRAC_PI_2)
            .unwrap();
        let v = pose.rotate_vector([0., 1., 0.]);
        assert!((v[2] - 1.).abs() < 1e-5);
        assert!(Rotation::from_scaled_axis([f32::NAN, 0., 0.]).is_err());
        assert!(x.advance_world([0.; 3], -1.).is_err());
    }
    #[test]
    fn decomposes_rotated_and_reflected_joint_matrices() {
        for q in [
            [0.2, 0.3, 0.4, 0.8],
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
        ] {
            let pose = JointPose {
                translation: [3., 2., 1.],
                scale: [-2., 3., 4.],
                rotation: Rotation::from_xyzw(q).unwrap(),
            };
            let matrix = pose.affine();
            let recovered = JointPose::from_affine(matrix).unwrap().affine();
            assert!(matrix
                .matrix()
                .iter()
                .zip(recovered.matrix())
                .all(|(a, b)| (a - b).abs() < 1e-4));
        }
    }
    fn joint(name: &str, parent: Option<usize>, x: f32) -> Joint {
        Joint {
            name: name.into(),
            parent,
            rest: JointPose {
                translation: [x, 0., 0.],
                ..Default::default()
            },
        }
    }
    #[test]
    fn unordered_hierarchy_and_bind_pose() {
        let s = Skeleton::new(vec![joint("child", Some(1), 2.), joint("root", None, 3.)]).unwrap();
        let mut pose = s.rest_pose();
        for m in s.skin_matrices(&pose).unwrap() {
            assert_eq!(m, Affine::default());
        }
        pose[1].translation[0] += 4.;
        assert_eq!(
            s.skin_matrices(&pose).unwrap()[0].point([1., 0., 0.]),
            [5., 0., 0.]
        );
    }
    #[test]
    fn rejects_cycles_and_invalid_weights() {
        assert!(Skeleton::new(vec![joint("a", Some(1), 0.), joint("b", Some(0), 0.)]).is_err());
        assert!(SkinWeights::new([4, 0, 0, 0], [1., 0., 0., 0.], 2).is_err());
        assert!(SkinWeights::new([0; 4], [0.; 4], 1).is_err());
    }
    #[test]
    fn quaternion_uses_shortest_arc() {
        let q = Rotation::from_xyzw([0., 1., 0., 1.]).unwrap();
        let neg = Rotation::from_xyzw(q.xyzw().map(|x| -x)).unwrap();
        let m = JointPose {
            rotation: q.slerp(neg, 0.5),
            ..Default::default()
        }
        .affine();
        let p = m.vector([1., 0., 0.]);
        assert!(p[0].abs() < 1e-5 && (p[2] + 1.).abs() < 1e-5);
        assert!(Rotation::from_xyzw([0.; 4]).is_err());
    }
}
