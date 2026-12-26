use gana_core::Affine;
use std::ops::{Add, Div, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3(pub f32, pub f32, pub f32);

impl V3 {
    pub fn dot(self, b: Self) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn cross(self, b: Self) -> Self {
        Self(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn unit(self) -> Self {
        let n = self.length();
        if n > 0.00001 {
            self / n
        } else {
            Self::default()
        }
    }
    pub fn from(a: [f32; 3]) -> Self {
        Self(a[0], a[1], a[2])
    }
    pub fn array(self) -> [f32; 3] {
        [self.0, self.1, self.2]
    }
}
impl Add for V3 {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1, self.2 + b.2)
    }
}
impl Sub for V3 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
}
impl Mul<f32> for V3 {
    type Output = Self;
    fn mul(self, n: f32) -> Self {
        Self(self.0 * n, self.1 * n, self.2 * n)
    }
}
impl Div<f32> for V3 {
    type Output = Self;
    fn div(self, n: f32) -> Self {
        self * (1.0 / n)
    }
}
impl Neg for V3 {
    type Output = Self;
    fn neg(self) -> Self {
        self * (-1.0)
    }
}

pub const AXES: [V3; 3] = [V3(1., 0., 0.), V3(0., 1., 0.), V3(0., 0., 1.)];

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub position: V3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub vertical_fov: f32,
}
impl Default for Camera {
    fn default() -> Self {
        let position = V3(7., 5., 9.);
        let d = (V3(0., 0.5, 0.) - position).unit();
        Self {
            position,
            yaw: d.0.atan2(d.2),
            pitch: d.1.asin(),
            roll: 0.,
            vertical_fov: Frustum::FOV,
        }
    }
}
impl Camera {
    /// Wireframe representation of a fixed 16:9 camera view for the editor.
    pub fn frustum_lines(self) -> [[V3; 2]; 8] {
        let (right, up, forward) = self.basis();
        let depth = 0.8;
        let height = depth * self.tangent();
        let width = height * (16. / 9.);
        let center = self.position + forward * depth;
        let corners = [
            center - right * width - up * height,
            center + right * width - up * height,
            center + right * width + up * height,
            center - right * width + up * height,
        ];
        std::array::from_fn(|i| {
            if i < 4 {
                [self.position, corners[i]]
            } else {
                [corners[i - 4], corners[(i - 3) % 4]]
            }
        })
    }

    pub fn forward(self) -> V3 {
        let (s, c) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        V3(s * cp, sp, c * cp)
    }
    pub fn tangent(self) -> f32 {
        (self.vertical_fov.to_radians() * 0.5).tan()
    }
    pub fn rotation(self) -> Result<gana_core::Rotation, String> {
        use gana_core::Rotation;
        let (sy, cy) = (self.yaw * 0.5).sin_cos();
        let (sp, cp) = (-self.pitch * 0.5).sin_cos();
        let (sr, cr) = (self.roll * 0.5).sin_cos();
        Ok(Rotation::from_xyzw([0., sy, 0., cy])?
            .compose(Rotation::from_xyzw([sp, 0., 0., cp])?)
            .compose(Rotation::from_xyzw([0., 0., sr, cr])?))
    }

    pub fn apply_cinematic_pose(&mut self, pose: gana_runtime::CinematicPose) {
        let direction = V3::from(pose.rotation.rotate_vector([0., 0., 1.]));
        let up = V3::from(pose.rotation.rotate_vector([0., 1., 0.]));
        self.position = V3::from(pose.position);
        self.yaw = direction.0.atan2(direction.2);
        self.pitch = direction.1.clamp(-1., 1.).asin();
        self.roll = 0.;
        let (right, base_up, _) = self.basis();
        self.roll = up.dot(right).atan2(up.dot(base_up));
        self.vertical_fov = pose.vertical_fov;
    }
    pub fn basis(self) -> (V3, V3, V3) {
        let f = self.forward();
        let (sy, cy) = self.yaw.sin_cos();
        let r = V3(-cy, 0., sy);
        let u = r.cross(f).unit();
        let (sr, cr) = self.roll.sin_cos();
        (r * cr - u * sr, r * sr + u * cr, f)
    }
    pub fn view_matrix(self) -> [f32; 16] {
        let (r, u, f) = self.basis();
        gana_runtime::render_view_matrix(self.position.array(), r.array(), u.array(), f.array())
    }

    pub fn render_camera(self, viewport: [u32; 2]) -> Result<gana_runtime::RenderCamera, String> {
        let (right, up, forward) = self.basis();
        gana_runtime::RenderCamera::perspective(
            self.position.array(),
            [right.array(), up.array(), forward.array()],
            self.vertical_fov.to_radians(),
            viewport,
            [Frustum::NEAR, Frustum::FAR],
        )
    }
    pub fn ray(self, x: f32, y: f32, width: f32, height: f32) -> V3 {
        if width >= 1. && height >= 1. && width.fract() == 0. && height.fract() == 0. {
            if let Ok(camera) = self.render_camera([width as u32, height as u32]) {
                let ndc = [2. * x / width - 1., 1. - 2. * y / height];
                if let Some(direction) = camera.ray_at_ndc(ndc) {
                    return V3::from(direction);
                }
            }
        }
        let (r, u, f) = self.basis();
        let t = self.tangent();
        let nx = 2. * x / width.max(1.) - 1.;
        let ny = 1. - 2. * y / height.max(1.);
        (f + r * (nx * t * width / height.max(1.)) + u * (ny * t)).unit()
    }
    pub fn project(self, p: V3, width: f32, height: f32) -> Option<(f32, f32)> {
        let (r, u, f) = self.basis();
        let d = p - self.position;
        let z = d.dot(f);
        if z < 0.05 || width <= 0. || height <= 0. {
            return None;
        }
        let t = self.tangent();
        Some((
            (1. + d.dot(r) / (z * t * width / height)) * width * 0.5,
            (1. - d.dot(u) / (z * t)) * height * 0.5,
        ))
    }
}

/// Camera-space planes matching the viewport projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    planes: [(V3, f32); 6],
    origin: V3,
}

impl Frustum {
    pub const NEAR: f32 = 0.05;
    pub const FAR: f32 = 5000.;
    pub const FOV: f32 = 45.;

    pub fn new(camera: Camera, aspect: f32) -> Self {
        let (right, up, forward) = camera.basis();
        let height = camera.tangent();
        let width = height * aspect;
        Self {
            origin: camera.position,
            planes: [
                (forward, -Self::NEAR),
                (forward * -1., Self::FAR),
                (forward * width + right, 0.),
                (forward * width - right, 0.),
                (forward * height + up, 0.),
                (forward * height - up, 0.),
            ],
        }
    }

    /// Conservative sphere test. Plane normals need not have unit length.
    pub fn intersects_sphere(&self, center: V3, radius: f32) -> bool {
        let relative = center - self.origin;
        self.planes.iter().all(|&(normal, offset)| {
            let distance = normal.dot(relative) + offset;
            let extent = normal.length() * radius;
            !distance.is_finite()
                || !extent.is_finite()
                || distance + extent >= -0.001 * (1. + distance.abs() + extent.abs())
        })
    }

    /// Test a transformed local box using its support point on each plane.
    /// Invalid input stays visible so a numerical error cannot hide geometry.
    pub fn intersects(&self, bounds: [[f32; 3]; 2], world: Affine) -> bool {
        let center = std::array::from_fn(|i| bounds[0][i] * 0.5 + bounds[1][i] * 0.5);
        let extent = std::array::from_fn::<_, 3, _>(|i| (bounds[1][i] - bounds[0][i]) * 0.5);
        let relative = V3::from(world.point(center)) - self.origin;
        for &(normal, offset) in &self.planes {
            let radius: f32 = (0..3)
                .map(|i| normal.dot(V3::from(world.basis[i])).abs() * extent[i])
                .sum();
            let distance = normal.dot(relative) + offset;
            if distance.is_finite()
                && radius.is_finite()
                && distance + radius < -0.001 * (1. + distance.abs() + radius.abs())
            {
                return false;
            }
        }
        true
    }
}

pub fn hit_cube(origin: V3, direction: V3, world: Affine) -> Option<f32> {
    let inverse = world.inverse()?;
    let o = inverse.point(origin.array());
    let d = inverse.vector(direction.array());
    let mut near = 0.0_f32;
    let mut far = f32::INFINITY;
    for i in 0..3 {
        if d[i].abs() < 0.000001 {
            if o[i].abs() > 0.5 {
                return None;
            }
        } else {
            let a = (-0.5 - o[i]) / d[i];
            let b = (0.5 - o[i]) / d[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if far < near {
                return None;
            }
        }
    }
    Some(near)
}

pub fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let l = dx * dx + dy * dy;
    if l < 0.001 {
        return (f32::INFINITY, 0.);
    }
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l).clamp(0., 1.);
    (
        ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt(),
        t,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_projection_matches_editor_projection_and_picking_with_roll() {
        for (yaw, pitch, roll, width, height) in [
            (0., 0., 0., 800, 800),
            (1.2, -0.7, 0.8, 1920, 1080),
            (-2., 1.4, -1.5, 600, 1000),
        ] {
            let camera = Camera {
                yaw,
                pitch,
                roll,
                vertical_fov: 75.,
                ..Camera::default()
            };
            let shared = camera.render_camera([width, height]).unwrap();
            let (right, up, forward) = camera.basis();
            let point = camera.position + forward * 12. + right * 2. + up * 1.;
            let m = shared.view_projection();
            let p = [point.0, point.1, point.2, 1.];
            let clip: [f32; 4] =
                std::array::from_fn(|row| (0..4).map(|col| m[col * 4 + row] * p[col]).sum());
            let (x, y) = camera.project(point, width as f32, height as f32).unwrap();
            let nx = 2. * x / width as f32 - 1.;
            let ny = 1. - 2. * y / height as f32;
            assert!((clip[0] / clip[3] - nx).abs() < 0.0001);
            assert!((clip[1] / clip[3] - ny).abs() < 0.0001);
            let ray = camera.ray(x, y, width as f32, height as f32);
            assert!((ray - (point - camera.position).unit()).length() < 0.0001);
            assert_eq!(shared.view_matrix(), camera.view_matrix());
        }
    }

    #[test]
    fn cinematic_rotation_round_trips_camera_basis_and_roll() {
        for (yaw, pitch, roll) in [(0., 0., 1.), (1.2, -0.7, -0.8), (-2., 1.5, 2.)] {
            let original = Camera {
                yaw,
                pitch,
                roll,
                vertical_fov: 75.,
                ..Camera::default()
            };
            let pose = gana_runtime::CinematicPose {
                position: original.position.array(),
                rotation: original.rotation().unwrap(),
                vertical_fov: original.vertical_fov,
            };
            let mut restored = Camera::default();
            restored.apply_cinematic_pose(pose);
            let (r, u, f) = original.basis();
            let (rr, uu, ff) = restored.basis();
            assert!((r - rr).length() < 1e-4);
            assert!((u - uu).length() < 1e-4);
            assert!((f - ff).length() < 1e-4);
            assert_eq!(restored.vertical_fov, 75.);
        }
    }

    #[test]
    fn camera_fov_controls_projection_rays_and_frustum() {
        let mut camera = Camera {
            position: V3::default(),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            vertical_fov: 45.,
        };
        let point = V3(0., 6., 10.);
        let narrow = camera.project(point, 800., 800.).unwrap().1;
        assert!(!Frustum::new(camera, 1.).intersects_sphere(point, 0.));
        camera.vertical_fov = 90.;
        let wide = camera.project(point, 800., 800.).unwrap().1;
        assert!(wide > narrow);
        assert!(Frustum::new(camera, 1.).intersects_sphere(point, 0.));
        let ray = camera.ray(400., wide, 800., 800.);
        assert!((ray - point.unit()).length() < 1e-5);
    }
    use gana_core::Transform;
    #[test]
    fn camera_frustum_gizmo_keeps_shape_at_vertical_pitch() {
        let camera = Camera {
            position: V3(2., 3., 4.),
            yaw: 0.7,
            pitch: std::f32::consts::FRAC_PI_2,
            roll: 0.,
            vertical_fov: 45.,
        };
        let lines = camera.frustum_lines();
        for line in &lines[..4] {
            assert_eq!(line[0], camera.position);
        }
        let width = (lines[4][1] - lines[4][0]).length();
        let height = (lines[5][1] - lines[5][0]).length();
        assert!((width / height - 16. / 9.).abs() < 1e-5);
        assert_eq!(lines[7][1], lines[4][0]);
    }
    #[test]
    fn frustum_keeps_intersecting_boxes_and_rejects_outside() {
        let camera = Camera {
            position: V3::default(),
            yaw: 0.,
            pitch: 0.,
            roll: 0.,
            vertical_fov: 45.,
        };
        let frustum = Frustum::new(camera, 1.);
        let bounds = [[-0.5; 3], [0.5; 3]];
        let at = |position| {
            Affine::from_transform(&Transform {
                position,
                ..Transform::default()
            })
        };
        assert!(frustum.intersects(bounds, at([0., 0., 3.])));
        assert!(frustum.intersects(bounds, at([1.5, 0., 3.])));
        assert!(!frustum.intersects(bounds, at([4., 0., 3.])));
        assert!(!frustum.intersects(bounds, at([0., 0., -2.])));
        assert!(!frustum.intersects(bounds, at([0., 0., 6000.])));
        assert!(frustum.intersects(bounds, at([0., 0., 0.])));
        assert!(frustum.intersects(bounds, at([f32::NAN, 0., 0.])));
    }

    fn corner_visible(frustum: &Frustum, bounds: [[f32; 3]; 2], world: Affine) -> bool {
        let points: [V3; 8] = std::array::from_fn(|corner| {
            V3::from(world.point(std::array::from_fn(|axis| {
                bounds[(corner >> axis) & 1][axis]
            }))) - frustum.origin
        });
        frustum
            .planes
            .iter()
            .all(|&(n, d)| points.iter().any(|&p| n.dot(p) + d >= 0.))
    }

    #[test]
    fn transformed_boxes_never_reject_corner_visible_bounds() {
        let frustum = Frustum::new(Camera::default(), 1.7);
        let bounds = [[-2., -0.3, -1.], [0.8, 3., 2.]];
        for i in 0..3000 {
            let t = i as f32;
            let parent = Affine::from_transform(&Transform {
                position: [
                    (t * 0.73).sin() * 60.,
                    (t * 0.17).cos() * 25.,
                    (t * 0.31).sin() * 70.,
                ],
                rotation: [t % 360., (t * 3.) % 360., 20.],
                scale: [2., 0.7, 1.3],
            });
            let child = Affine::from_transform(&Transform {
                rotation: [15., t % 180., 45.],
                ..Transform::default()
            });
            let world = parent.compose(child);
            if corner_visible(&frustum, bounds, world) {
                assert!(frustum.intersects(bounds, world), "box {i}");
            }
        }
    }

    #[test]
    #[ignore = "manual CPU visibility benchmark"]
    fn visibility_benchmark() {
        use std::{hint::black_box, time::Instant};
        let frustum = Frustum::new(Camera::default(), 16. / 9.);
        let worlds: Vec<_> = (0..100_000)
            .map(|i| {
                Affine::from_transform(&Transform {
                    position: [(i % 400) as f32 - 200., 0., (i / 400) as f32 - 125.],
                    ..Transform::default()
                })
            })
            .collect();
        let bounds = [[-0.5; 3], [0.5; 3]];
        let start = Instant::now();
        let corners = worlds
            .iter()
            .filter(|&&w| corner_visible(&frustum, bounds, black_box(w)))
            .count();
        let corner_time = start.elapsed();
        let start = Instant::now();
        let support = worlds
            .iter()
            .filter(|&&w| frustum.intersects(bounds, black_box(w)))
            .count();
        println!(
            "corners {corners} in {corner_time:?}, support {support} in {:?}",
            start.elapsed()
        );
        assert!(support >= corners);
    }
    #[test]
    fn center_ray_and_projection_agree() {
        let c = Camera::default();
        let p = V3(0., 0.5, 0.);
        let (x, y) = c.project(p, 800., 600.).unwrap();
        let ray = c.ray(x, y, 800., 600.);
        assert!(ray.dot((p - c.position).unit()) > 0.9999);
    }
    #[test]
    fn picks_scaled_rotated_cube() {
        let t = Transform {
            position: [2., 0., 0.],
            rotation: [0., 45., 0.],
            scale: [2., 1., 1.],
        };
        assert!(hit_cube(V3(2., 0., 5.), V3(0., 0., -1.), Affine::from_transform(&t)).is_some());
        assert!(hit_cube(V3(8., 0., 5.), V3(0., 0., -1.), Affine::from_transform(&t)).is_none());
    }
}
