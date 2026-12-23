use crate::Interpolation;

#[derive(Clone, Debug)]
pub struct MorphKey {
    pub time: f32,
    pub values: Vec<f32>,
    pub incoming: Vec<f32>,
    pub outgoing: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct MorphAnimation {
    pub name: String,
    mode: Interpolation,
    keys: Vec<MorphKey>,
    count: usize,
}

impl MorphAnimation {
    pub fn new(
        name: String,
        mode: Interpolation,
        keys: Vec<MorphKey>,
        count: usize,
    ) -> Result<Self, String> {
        if count == 0
            || count > 128
            || keys.is_empty()
            || keys.len().saturating_mul(count) > 4_000_000
        {
            return Err("Invalid morph animation size".into());
        }
        for (i, k) in keys.iter().enumerate() {
            if !k.time.is_finite()
                || k.time < 0.
                || (i > 0 && keys[i - 1].time >= k.time)
                || k.values.len() != count
                || k.incoming.len() != count
                || k.outgoing.len() != count
                || !k
                    .values
                    .iter()
                    .chain(&k.incoming)
                    .chain(&k.outgoing)
                    .all(|v| v.is_finite())
            {
                return Err("Invalid morph animation key".into());
            }
        }
        Ok(Self {
            name,
            mode,
            keys,
            count,
        })
    }
    pub fn duration(&self) -> f32 {
        self.keys.last().unwrap().time
    }
    pub fn weight_count(&self) -> usize {
        self.count
    }

    /// Insert or replace a weight key. Existing cubic tangents are retained.
    pub fn with_weight_key(&self, time: f32, values: Vec<f32>) -> Result<Self, String> {
        if !time.is_finite()
            || time < 0.
            || values.len() != self.count
            || values.iter().any(|v| !v.is_finite())
        {
            return Err("Invalid morph weight key".into());
        }
        let mut keys = self.keys.clone();
        match keys.binary_search_by(|key| key.time.total_cmp(&time)) {
            Ok(index) => keys[index].values = values,
            Err(index) => keys.insert(
                index,
                MorphKey {
                    time,
                    values,
                    incoming: vec![0.; self.count],
                    outgoing: vec![0.; self.count],
                },
            ),
        }
        Self::new(self.name.clone(), self.mode, keys, self.count)
    }
    pub fn sample(&self, time: f32) -> Result<Vec<f32>, String> {
        if !time.is_finite() {
            return Err("Invalid morph time".into());
        }
        let upper = self.keys.partition_point(|k| k.time <= time);
        if upper == 0 {
            return Ok(self.keys[0].values.clone());
        }
        let a = &self.keys[upper - 1];
        if upper == self.keys.len() || self.mode == Interpolation::Step {
            return Ok(a.values.clone());
        }
        let b = &self.keys[upper];
        let dt = b.time - a.time;
        let t = (time - a.time) / dt;
        let values: Vec<_> = (0..self.count)
            .map(|i| match self.mode {
                Interpolation::Step => a.values[i],
                Interpolation::Linear => a.values[i] * (1. - t) + b.values[i] * t,
                Interpolation::Cubic => {
                    let t2 = t * t;
                    let t3 = t2 * t;
                    (2. * t3 - 3. * t2 + 1.) * a.values[i]
                        + (t3 - 2. * t2 + t) * dt * a.outgoing[i]
                        + (-2. * t3 + 3. * t2) * b.values[i]
                        + (t3 - t2) * dt * b.incoming[i]
                }
            })
            .collect();
        if values.iter().any(|v| !v.is_finite()) {
            return Err("Morph animation overflow".into());
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weight_keys_insert_replace_and_validate_without_changing_source() {
        let key = |time, value| MorphKey {
            time,
            values: vec![value],
            incoming: vec![0.2],
            outgoing: vec![0.3],
        };
        let clip = MorphAnimation::new(
            "face".into(),
            Interpolation::Cubic,
            vec![key(0., 0.), key(2., 1.)],
            1,
        )
        .unwrap();
        let inserted = clip.with_weight_key(1., vec![0.8]).unwrap();
        assert_eq!(inserted.sample(1.).unwrap(), [0.8]);
        let replaced = inserted.with_weight_key(2., vec![0.5]).unwrap();
        assert_eq!(replaced.sample(2.).unwrap(), [0.5]);
        assert_eq!(replaced.keys[2].outgoing, [0.3]);
        assert_eq!(clip.sample(2.).unwrap(), [1.]);
        assert!(clip.with_weight_key(f32::NAN, vec![1.]).is_err());
        assert!(clip.with_weight_key(1., vec![]).is_err());
    }
    #[test]
    fn samples_cubic_weight_channels() {
        let key = |time, value| MorphKey {
            time,
            values: vec![value],
            incoming: vec![0.],
            outgoing: vec![0.],
        };
        let clip = MorphAnimation::new(
            "smile".into(),
            Interpolation::Cubic,
            vec![key(0., 0.), key(2., 1.)],
            1,
        )
        .unwrap();
        assert_eq!(clip.sample(1.).unwrap(), [0.5]);
    }
}
