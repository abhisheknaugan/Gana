use gana_core::Rotation;

#[derive(Clone, Copy, Debug)]
pub struct CameraKey {
    pub time: f64,
    pub position: [f32; 3],
    pub rotation: Rotation,
    pub vertical_fov: f32,
}
#[derive(Clone, Copy, Debug)]
pub struct CinematicPose {
    pub position: [f32; 3],
    pub rotation: Rotation,
    pub vertical_fov: f32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraInterpolation {
    Linear,
    Smooth,
    /// Time-aware cubic interpolation of position, with slerp for rotation.
    Cubic,
}

/// A camera sequence sampled in seconds.
pub struct CameraSequence {
    keys: Vec<CameraKey>,
    interpolation: CameraInterpolation,
}
impl CameraSequence {
    pub fn new(keys: Vec<CameraKey>, interpolation: CameraInterpolation) -> Result<Self, String> {
        if keys.is_empty() || keys.len() > 100_000 {
            return Err("Invalid camera key count".into());
        }
        for (i, k) in keys.iter().enumerate() {
            if !k.time.is_finite()
                || k.time < 0.
                || (i > 0 && keys[i - 1].time >= k.time)
                || !k.position.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
                || !k.vertical_fov.is_finite()
                || !(1. ..179.).contains(&k.vertical_fov)
            {
                return Err("Invalid camera key".into());
            }
        }
        Ok(Self {
            keys,
            interpolation,
        })
    }
    pub fn duration(&self) -> f64 {
        self.keys.last().unwrap().time
    }
    pub fn sample(&self, time: f64) -> Result<CinematicPose, String> {
        if !time.is_finite() {
            return Err("Invalid cinematic time".into());
        }
        let upper = self.keys.partition_point(|k| k.time <= time);
        let a = self.keys[upper.saturating_sub(1)];
        if upper == 0 || upper == self.keys.len() {
            return Ok(CinematicPose {
                position: a.position,
                rotation: a.rotation,
                vertical_fov: a.vertical_fov,
            });
        }
        let b = self.keys[upper];
        let mut t = ((time - a.time) / (b.time - a.time)) as f32;
        if self.interpolation == CameraInterpolation::Smooth {
            t = t * t * (3. - 2. * t);
        }
        let position = if self.interpolation == CameraInterpolation::Cubic {
            let before = self.keys[upper.saturating_sub(2)];
            let after = self.keys[(upper + 1).min(self.keys.len() - 1)];
            let span = b.time - a.time;
            let u = f64::from(t);
            let h00 = 2. * u * u * u - 3. * u * u + 1.;
            let h10 = u * u * u - 2. * u * u + u;
            let h01 = -2. * u * u * u + 3. * u * u;
            let h11 = u * u * u - u * u;
            std::array::from_fn(|i| {
                let p0 = f64::from(a.position[i]);
                let p1 = f64::from(b.position[i]);
                let m0 = (p1 - f64::from(before.position[i])) * (span / (b.time - before.time));
                let m1 = (f64::from(after.position[i]) - p0) * (span / (after.time - a.time));
                (h00 * p0 + h10 * m0 + h01 * p1 + h11 * m1) as f32
            })
        } else {
            std::array::from_fn(|i| a.position[i] * (1. - t) + b.position[i] * t)
        };
        Ok(CinematicPose {
            position,
            rotation: a.rotation.slerp(b.rotation, t),
            vertical_fov: a.vertical_fov * (1. - t) + b.vertical_fov * t,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cubic_camera_respects_uneven_key_times() {
        let keys = [(0., 0.), (1., 1.), (3., 3.), (4., 4.)]
            .into_iter()
            .map(|(time, x)| CameraKey {
                time,
                position: [x, 0., 0.],
                rotation: Rotation::default(),
                vertical_fov: 60.,
            })
            .collect();
        let seq = CameraSequence::new(keys, CameraInterpolation::Cubic).unwrap();
        assert_eq!(seq.sample(1.).unwrap().position, [1., 0., 0.]);
        assert!((seq.sample(2.).unwrap().position[0] - 2.).abs() < 1e-6);
        assert_eq!(seq.sample(8.).unwrap().position, [4., 0., 0.]);
    }
    #[test]
    fn camera_sequence_interpolates_and_clamps() {
        let key = |time, x| CameraKey {
            time,
            position: [x, 0., 0.],
            rotation: Rotation::default(),
            vertical_fov: 60.,
        };
        let seq = CameraSequence::new(vec![key(0., 0.), key(2., 4.)], CameraInterpolation::Smooth)
            .unwrap();
        assert_eq!(seq.sample(1.).unwrap().position, [2., 0., 0.]);
        assert_eq!(seq.sample(9.).unwrap().position, [4., 0., 0.]);
    }
}
