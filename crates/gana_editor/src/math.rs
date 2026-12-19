use gana_core::Transform;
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

fn rotate_x(v: V3, a: f32) -> V3 {
    let (s, c) = a.to_radians().sin_cos();
    V3(v.0, c * v.1 - s * v.2, s * v.1 + c * v.2)
}
fn rotate_y(v: V3, a: f32) -> V3 {
    let (s, c) = a.to_radians().sin_cos();
    V3(c * v.0 + s * v.2, v.1, -s * v.0 + c * v.2)
}
fn rotate_z(v: V3, a: f32) -> V3 {
    let (s, c) = a.to_radians().sin_cos();
    V3(c * v.0 - s * v.1, s * v.0 + c * v.1, v.2)
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub position: V3,
    pub yaw: f32,
    pub pitch: f32,
}
impl Default for Camera {
    fn default() -> Self {
        let position = V3(7., 5., 9.);
        let d = (V3(0., 0.5, 0.) - position).unit();
        Self {
            position,
            yaw: d.0.atan2(d.2),
            pitch: d.1.asin(),
        }
    }
}
impl Camera {
    pub fn forward(self) -> V3 {
        let (s, c) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        V3(s * cp, sp, c * cp)
    }
    pub fn basis(self) -> (V3, V3, V3) {
        let f = self.forward();
        let r = f.cross(AXES[1]).unit();
        let u = r.cross(f).unit();
        (r, u, f)
    }
    pub fn view_matrix(self) -> [f32; 16] {
        let (r, u, f) = self.basis();
        let p = self.position;
        [
            r.0,
            u.0,
            -f.0,
            0.,
            r.1,
            u.1,
            -f.1,
            0.,
            r.2,
            u.2,
            -f.2,
            0.,
            -r.dot(p),
            -u.dot(p),
            f.dot(p),
            1.,
        ]
    }
    pub fn ray(self, x: f32, y: f32, width: f32, height: f32) -> V3 {
        let (r, u, f) = self.basis();
        let t = (45.0_f32.to_radians() * 0.5).tan();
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
        let t = (45.0_f32.to_radians() * 0.5).tan();
        Some((
            (1. + d.dot(r) / (z * t * width / height)) * width * 0.5,
            (1. - d.dot(u) / (z * t)) * height * 0.5,
        ))
    }
}

pub fn hit_cube(origin: V3, direction: V3, transform: &Transform) -> Option<f32> {
    let [rx, ry, rz] = transform.rotation;
    let s = transform.scale;
    if s.iter().any(|v| v.abs() < 0.001) {
        return None;
    }
    let inverse = |v| rotate_x(rotate_y(rotate_z(v, -rz), -ry), -rx);
    let a = inverse(origin - V3::from(transform.position));
    let b = inverse(direction);
    let o = [a.0 / s[0], a.1 / s[1], a.2 / s[2]];
    let d = [b.0 / s[0], b.1 / s[1], b.2 / s[2]];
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
        assert!(hit_cube(V3(2., 0., 5.), V3(0., 0., -1.), &t).is_some());
        assert!(hit_cube(V3(8., 0., 5.), V3(0., 0., -1.), &t).is_none());
    }
}
