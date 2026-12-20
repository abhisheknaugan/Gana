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
        Ok(CinematicPose {
            position: std::array::from_fn(|i| a.position[i] * (1. - t) + b.position[i] * t),
            rotation: a.rotation.slerp(b.rotation, t),
            vertical_fov: a.vertical_fov * (1. - t) + b.vertical_fov * t,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
