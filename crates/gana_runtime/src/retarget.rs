use gana_core::{JointPose, Rotation, Skeleton};
use std::collections::HashSet;

#[derive(Clone, Debug)]
struct Mapping {
    source: usize,
    target: usize,
    basis: Rotation,
}

/// Maps local rotation changes between two rest skeletons.
#[derive(Clone, Debug)]
pub struct Retargeter {
    mappings: Vec<Mapping>,
    source_rest: Vec<JointPose>,
    target_rest: Vec<JointPose>,
}

impl Retargeter {
    /// Joint pairs are source and target indices. Unmapped joints retain their rest pose.
    pub fn new(
        source: &Skeleton,
        target: &Skeleton,
        pairs: &[(usize, usize)],
    ) -> Result<Self, String> {
        if pairs.is_empty() {
            return Err("Retarget mapping is empty".into());
        }
        let source_pose = source.rest_pose();
        let target_pose = target.rest_pose();
        if source_pose
            .iter()
            .chain(&target_pose)
            .any(|p| p.scale.iter().any(|v| (*v - 1.).abs() > 1e-5))
        {
            return Err("Retargeting requires unit rest scales".into());
        }
        let source_global = source.global_pose(&source_pose)?;
        let target_global = target.global_pose(&target_pose)?;
        let mut used = HashSet::new();
        let mut mappings = Vec::with_capacity(pairs.len());
        for &(s, t) in pairs {
            if s >= source_pose.len() || t >= target_pose.len() || !used.insert(t) {
                return Err("Invalid or duplicate retarget joint".into());
            }
            let sr = JointPose::from_affine(source_global[s])?.rotation;
            let tr = JointPose::from_affine(target_global[t])?.rotation;
            mappings.push(Mapping {
                source: s,
                target: t,
                basis: tr.inverse().compose(sr),
            });
        }
        Ok(Self {
            mappings,
            source_rest: source_pose,
            target_rest: target_pose,
        })
    }

    /// Transfer rotations, preserving target translations and proportions.
    pub fn apply(&self, pose: &[JointPose]) -> Result<Vec<JointPose>, String> {
        if pose.len() != self.source_rest.len() {
            return Err("Source pose length mismatch".into());
        }
        let mut output = self.target_rest.clone();
        for m in &self.mappings {
            let current = pose.get(m.source).ok_or("Source mapping mismatch")?;
            current.validate()?;
            let rest = self.source_rest[m.source].rotation;
            let delta = rest.inverse().compose(current.rotation);
            let target_rest = output
                .get(m.target)
                .ok_or("Target mapping mismatch")?
                .rotation;
            output[m.target].rotation = target_rest
                .compose(m.basis)
                .compose(delta)
                .compose(m.basis.inverse());
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Joint;
    #[test]
    fn transfers_rotation_and_preserves_target_proportions() {
        let make = |length| {
            Skeleton::new(vec![
                Joint {
                    name: "root".into(),
                    parent: None,
                    rest: JointPose::default(),
                },
                Joint {
                    name: "child".into(),
                    parent: Some(0),
                    rest: JointPose {
                        translation: [length, 0., 0.],
                        ..Default::default()
                    },
                },
            ])
            .unwrap()
        };
        let source = make(1.);
        let target = make(3.);
        let map = Retargeter::new(&source, &target, &[(1, 1)]).unwrap();
        let mut pose = source.rest_pose();
        pose[1].rotation = Rotation::from_xyzw([0., 0., 1., 1.]).unwrap();
        let out = map.apply(&pose).unwrap();
        assert_eq!(out[1].translation, [3., 0., 0.]);
        assert_eq!(out[1].rotation, pose[1].rotation);
    }
}
