use crate::Retargeter;
use gana_core::Skeleton;
use std::collections::HashSet;

/// Portable one-to-one source and target joint names for retargeting.
#[derive(Clone, Debug)]
pub struct RetargetMap {
    pairs: Vec<(String, String)>,
}

impl RetargetMap {
    pub const MAX_BYTES: usize = 2 * 1024 * 1024;
    const HEADER: &'static str = "gana-retarget-map 1";

    pub fn new(pairs: Vec<(String, String)>) -> Result<Self, String> {
        let valid = |s: &str| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
        let mut sources = HashSet::new();
        let mut targets = HashSet::new();
        if pairs.is_empty()
            || pairs.len() > 4096
            || pairs.iter().any(|(s, t)| {
                !valid(s) || !valid(t) || !sources.insert(s.clone()) || !targets.insert(t.clone())
            })
        {
            return Err("Invalid or duplicate retarget name".into());
        }
        Ok(Self { pairs })
    }

    pub fn pairs(&self) -> &[(String, String)] {
        &self.pairs
    }

    pub fn encode(&self) -> String {
        let mut text = format!("{}\n", Self::HEADER);
        for (source, target) in &self.pairs {
            text.push_str(source);
            text.push('\t');
            text.push_str(target);
            text.push('\n');
        }
        text
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > Self::MAX_BYTES {
            return Err("Retarget map is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(Self::HEADER) {
            return Err("Unsupported retarget map".into());
        }
        let pairs = lines
            .map(|line| {
                let (source, target) = line
                    .split_once('\t')
                    .ok_or("Expected tab-separated joint names")?;
                Ok((source.to_owned(), target.to_owned()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::new(pairs)
    }

    pub fn resolve(&self, source: &Skeleton, target: &Skeleton) -> Result<Retargeter, String> {
        let names: Vec<_> = self
            .pairs
            .iter()
            .map(|(s, t)| (s.as_str(), t.as_str()))
            .collect();
        Retargeter::from_joint_names(source, target, &names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Joint, JointPose};

    #[test]
    fn retarget_map_round_trips_and_resolves_distinct_names() {
        let map = RetargetMap::new(vec![("left hip".into(), "pelvis".into())]).unwrap();
        let decoded = RetargetMap::decode(&map.encode()).unwrap();
        assert_eq!(decoded.pairs(), map.pairs());
        let rig = |name: &str| {
            Skeleton::new(vec![Joint {
                name: name.into(),
                parent: None,
                rest: JointPose::default(),
            }])
            .unwrap()
        };
        assert_eq!(
            decoded
                .resolve(&rig("left hip"), &rig("pelvis"))
                .unwrap()
                .mapped_joint_count(),
            1
        );
        assert!(decoded.resolve(&rig("other"), &rig("pelvis")).is_err());
        assert!(RetargetMap::decode("gana-retarget-map 1\na\tb\na\tc\n").is_err());
        assert!(RetargetMap::decode("gana-retarget-map 2\na\tb\n").is_err());
        assert!(RetargetMap::decode("gana-retarget-map 1\na\tb\tc\n").is_err());
    }
}
