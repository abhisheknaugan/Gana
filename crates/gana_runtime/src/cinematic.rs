use gana_core::Rotation;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq)]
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
#[derive(Clone, Debug)]
pub struct CameraSequence {
    keys: Vec<CameraKey>,
    interpolation: CameraInterpolation,
}
impl CameraSequence {
    /// Return a sequence in the shifted local frame, preserving key times and rotations.
    pub fn shifted_origin(&self, delta: [f32; 3]) -> Result<Self, String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid camera origin shift".into());
        }
        let mut keys = self.keys.clone();
        for key in &mut keys {
            key.position = crate::spatial_origin::shifted_bounded_position(key.position, delta)?;
        }
        Self::new(keys, self.interpolation)
    }

    pub fn keys(&self) -> &[CameraKey] {
        &self.keys
    }

    pub fn interpolation(&self) -> CameraInterpolation {
        self.interpolation
    }

    /// Encode a portable, versioned camera sequence.
    pub fn encode(&self) -> Result<String, String> {
        let mode = match self.interpolation {
            CameraInterpolation::Linear => "linear",
            CameraInterpolation::Smooth => "smooth",
            CameraInterpolation::Cubic => "cubic",
        };
        let mut out = format!("gana-camera 1\ninterpolation {mode}\n");
        for key in &self.keys {
            let [x, y, z] = key.position;
            let [qx, qy, qz, qw] = key.rotation.xyzw();
            writeln!(
                &mut out,
                "key {} {x} {y} {z} {qx} {qy} {qz} {qw} {}",
                key.time, key.vertical_fov
            )
            .map_err(|e| e.to_string())?;
            if out.len() > 16 * 1024 * 1024 {
                return Err("Camera sequence exceeds size limit".into());
            }
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > 16 * 1024 * 1024 {
            return Err("Camera sequence exceeds size limit".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-camera 1") {
            return Err("Unsupported camera sequence format".into());
        }
        let interpolation = match lines.next() {
            Some("interpolation linear") => CameraInterpolation::Linear,
            Some("interpolation smooth") => CameraInterpolation::Smooth,
            Some("interpolation cubic") => CameraInterpolation::Cubic,
            _ => return Err("Invalid camera interpolation".into()),
        };
        let mut keys = Vec::new();
        for line in lines {
            if keys.len() >= 100_000 {
                return Err("Too many camera keys".into());
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 10 || fields[0] != "key" {
                return Err("Invalid camera key record".into());
            }
            let time = fields[1]
                .parse::<f64>()
                .map_err(|_| "Invalid camera key time")?;
            let mut values = [0f32; 8];
            for (value, field) in values.iter_mut().zip(&fields[2..]) {
                *value = field.parse().map_err(|_| "Invalid camera key value")?;
            }
            keys.push(CameraKey {
                time,
                position: [values[0], values[1], values[2]],
                rotation: Rotation::from_xyzw([values[3], values[4], values[5], values[6]])?,
                vertical_fov: values[7],
            });
        }
        Self::new(keys, interpolation)
    }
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
    fn camera_sequence_codec_round_trips_and_rejects_invalid_data() {
        let keys = vec![
            CameraKey {
                time: 0.,
                position: [1., 2., 3.],
                rotation: Rotation::default(),
                vertical_fov: 45.,
            },
            CameraKey {
                time: 2.,
                position: [5., 6., 7.],
                rotation: Rotation::between([0., 0., 1.], [1., 0., 0.]).unwrap(),
                vertical_fov: 75.,
            },
        ];
        for mode in [
            CameraInterpolation::Linear,
            CameraInterpolation::Smooth,
            CameraInterpolation::Cubic,
        ] {
            let seq = CameraSequence::new(keys.clone(), mode).unwrap();
            let text = seq.encode().unwrap();
            let restored = CameraSequence::decode(&text).unwrap();
            assert_eq!(restored.interpolation(), mode);
            let sample = restored.sample(1.).unwrap();
            assert_eq!(sample.position, [3., 4., 5.]);
            assert_eq!(sample.vertical_fov, 60.);
            assert!(CameraSequence::decode(&text.replace("key 2 ", "key 0 ")).is_err());
            assert!(CameraSequence::decode(&text.replace("key 0 ", "key NaN ")).is_err());
        }
        assert!(CameraSequence::decode("gana-camera 2\n").is_err());
        assert!(CameraSequence::decode(
            "gana-camera 1\ninterpolation linear\nkey 0 0 0 0 0 0 0 0 45\n"
        )
        .is_err());
    }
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
