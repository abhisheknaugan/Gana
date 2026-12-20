use gana_core::Rotation;

#[derive(Clone, Copy, Debug)]
pub struct RemotePose {
    pub time: f64,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub rotation: Rotation,
}

/// Time-ordered remote poses with bounded extrapolation.
pub struct PoseInterpolator {
    samples: Vec<RemotePose>,
    capacity: usize,
    max_extrapolation: f64,
}
impl PoseInterpolator {
    pub fn new(capacity: usize, max_extrapolation: f64) -> Result<Self, String> {
        if !(2..=256).contains(&capacity)
            || !max_extrapolation.is_finite()
            || !(0. ..=1.).contains(&max_extrapolation)
        {
            return Err("Invalid interpolation settings".into());
        }
        Ok(Self {
            samples: Vec::with_capacity(capacity),
            capacity,
            max_extrapolation,
        })
    }
    pub fn push(&mut self, sample: RemotePose) -> Result<(), String> {
        if !sample.time.is_finite()
            || sample.time < 0.
            || !sample
                .position
                .iter()
                .chain(&sample.velocity)
                .all(|v| v.is_finite() && v.abs() <= 1e9)
        {
            return Err("Invalid remote pose".into());
        }
        let i = self.samples.partition_point(|s| s.time < sample.time);
        if i < self.samples.len() && self.samples[i].time == sample.time {
            self.samples[i] = sample;
        } else {
            self.samples.insert(i, sample);
        }
        if self.samples.len() > self.capacity {
            self.samples.remove(0);
        }
        Ok(())
    }
    pub fn sample(&self, time: f64) -> Result<Option<RemotePose>, String> {
        if !time.is_finite() {
            return Err("Invalid interpolation time".into());
        }
        let Some(first) = self.samples.first() else {
            return Ok(None);
        };
        if time <= first.time {
            return Ok(Some(*first));
        }
        let upper = self.samples.partition_point(|s| s.time <= time);
        if upper == self.samples.len() {
            let mut last = *self.samples.last().unwrap();
            let dt = (time - last.time).clamp(0., self.max_extrapolation) as f32;
            last.position = std::array::from_fn(|i| last.position[i] + last.velocity[i] * dt);
            last.time += f64::from(dt);
            return Ok(Some(last));
        }
        let a = self.samples[upper - 1];
        let b = self.samples[upper];
        let t = ((time - a.time) / (b.time - a.time)) as f32;
        let mix = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] * (1. - t) + b[i] * t);
        Ok(Some(RemotePose {
            time,
            position: mix(a.position, b.position),
            velocity: mix(a.velocity, b.velocity),
            rotation: a.rotation.slerp(b.rotation, t),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolates_reordered_samples_and_limits_extrapolation() {
        let mut b = PoseInterpolator::new(3, 0.1).unwrap();
        let pose = |time, x| RemotePose {
            time,
            position: [x, 0., 0.],
            velocity: [1., 0., 0.],
            rotation: Rotation::default(),
        };
        b.push(pose(2., 2.)).unwrap();
        b.push(pose(0., 0.)).unwrap();
        assert_eq!(b.sample(1.).unwrap().unwrap().position[0], 1.);
        assert!((b.sample(5.).unwrap().unwrap().position[0] - 2.1).abs() < 1e-5);
    }
}
