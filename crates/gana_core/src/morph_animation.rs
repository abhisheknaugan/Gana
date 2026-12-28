use crate::{Interpolation, MorphTarget};
use std::{collections::HashMap, fmt::Write};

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
    /// Encode a named, rig-independent morph clip with its interpolation and tangents.
    pub fn encode_for_targets(&self, targets: &[MorphTarget]) -> Result<String, String> {
        Self::target_indices(targets)?;
        let valid_name =
            |s: &str| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
        if targets.len() != self.count
            || !valid_name(&self.name)
            || targets.iter().any(|t| !valid_name(&t.name))
        {
            return Err("Invalid morph document names or dimensions".into());
        }
        let mode = match self.mode {
            Interpolation::Step => "step",
            Interpolation::Linear => "linear",
            Interpolation::Cubic => "cubic",
        };
        let mut text = format!(
            "gana-morph-animation 1\nname\t{}\nmode\t{mode}\n",
            self.name
        );
        for target in targets {
            writeln!(&mut text, "target\t{}", target.name).unwrap();
        }
        for key in &self.keys {
            write!(&mut text, "key\t{}", key.time).unwrap();
            for value in key.values.iter().chain(&key.incoming).chain(&key.outgoing) {
                write!(&mut text, "\t{value}").unwrap();
            }
            text.push('\n');
        }
        Ok(text)
    }

    fn target_indices(targets: &[MorphTarget]) -> Result<HashMap<&str, usize>, String> {
        let indices: HashMap<_, _> = targets
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.as_str(), i))
            .collect();
        if targets.is_empty() || indices.len() != targets.len() {
            return Err("Invalid morph targets".into());
        }
        Ok(indices)
    }

    /// Decode by target name, reordering all values and tangents to the destination rig.
    pub fn decode_for_targets(text: &str, targets: &[MorphTarget]) -> Result<Self, String> {
        let indices = Self::target_indices(targets)?;
        let mut lines = text.lines();
        if lines.next() != Some("gana-morph-animation 1") {
            return Err("Unsupported morph document".into());
        }
        let name = lines
            .next()
            .and_then(|l| l.strip_prefix("name\t"))
            .ok_or("Missing morph name")?;
        if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err("Invalid morph name".into());
        }
        let mode = match lines.next() {
            Some("mode\tstep") => Interpolation::Step,
            Some("mode\tlinear") => Interpolation::Linear,
            Some("mode\tcubic") => Interpolation::Cubic,
            _ => return Err("Invalid morph interpolation".into()),
        };
        let mut order = Vec::with_capacity(targets.len());
        let mut seen = vec![false; targets.len()];
        for _ in targets {
            let target = lines
                .next()
                .and_then(|l| l.strip_prefix("target\t"))
                .ok_or("Missing morph target")?;
            let index = *indices
                .get(target)
                .ok_or_else(|| format!("Unknown morph target {target}"))?;
            if seen[index] {
                return Err("Duplicate morph target".into());
            }
            seen[index] = true;
            order.push(index);
        }
        let count = targets.len();
        let mut keys = Vec::new();
        for line in lines {
            let mut fields = line.split('\t');
            if fields.next() != Some("key") {
                return Err("Invalid morph key record".into());
            }
            let time = fields
                .next()
                .ok_or("Missing morph key time")?
                .parse::<f32>()
                .map_err(|_| "Invalid morph key time")?;
            let mut groups = [vec![0.; count], vec![0.; count], vec![0.; count]];
            for group in &mut groups {
                for &index in &order {
                    group[index] = fields
                        .next()
                        .ok_or("Missing morph key value")?
                        .parse()
                        .map_err(|_| "Invalid morph key value")?;
                }
            }
            if fields.next().is_some() {
                return Err("Unexpected morph key values".into());
            }
            let [values, incoming, outgoing] = groups;
            keys.push(MorphKey {
                time,
                values,
                incoming,
                outgoing,
            });
        }
        Self::new(name.into(), mode, keys, count)
    }
    pub fn new(
        name: String,
        mode: Interpolation,
        keys: Vec<MorphKey>,
        count: usize,
    ) -> Result<Self, String> {
        if count == 0 || keys.is_empty() || keys.len().checked_mul(count).is_none() {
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
    fn morph_channels_exceed_legacy_target_limit() {
        let targets: Vec<_> = (0..129)
            .map(|i| MorphTarget::new(format!("channel{i}"), 1, vec![]).unwrap())
            .collect();
        let key = MorphKey {
            time: 0.,
            values: vec![0.5; targets.len()],
            incoming: vec![0.; targets.len()],
            outgoing: vec![0.; targets.len()],
        };
        let clip = MorphAnimation::new(
            "face".into(),
            Interpolation::Linear,
            vec![key],
            targets.len(),
        )
        .unwrap();
        let text = clip.encode_for_targets(&targets).unwrap();
        let decoded = MorphAnimation::decode_for_targets(&text, &targets).unwrap();
        assert_eq!(decoded.sample(0.).unwrap(), vec![0.5; 129]);
    }
    #[test]
    fn morph_documents_reorder_named_channels_and_preserve_tangents() {
        let target = |name: &str| MorphTarget::new(name.into(), 1, vec![]).unwrap();
        let targets = vec![target("smile"), target("blink")];
        let reversed = vec![target("blink"), target("smile")];
        let key = |time, values: Vec<f32>| MorphKey {
            time,
            values,
            incoming: vec![0.1, 0.2],
            outgoing: vec![0.3, 0.4],
        };
        let clip = MorphAnimation::new(
            "face".into(),
            Interpolation::Cubic,
            vec![key(0., vec![0., 0.5]), key(1., vec![1., 0.])],
            2,
        )
        .unwrap();
        let text = clip.encode_for_targets(&targets).unwrap();
        let decoded = MorphAnimation::decode_for_targets(&text, &reversed).unwrap();
        assert_eq!(decoded.keys[0].values, [0.5, 0.]);
        assert_eq!(decoded.keys[0].outgoing, [0.4, 0.3]);
        assert_eq!(decoded.mode, Interpolation::Cubic);
        assert!(
            MorphAnimation::decode_for_targets(&text, &[target("other"), target("blink")]).is_err()
        );
        assert!(
            MorphAnimation::decode_for_targets(&text.replace("key\t0", "key\tNaN"), &targets)
                .is_err()
        );
    }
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
