use gana_core::{JointPose, Rotation, Skeleton};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
struct Mapping {
    source: usize,
    target: usize,
    basis: Rotation,
    roots: bool,
}

/// Maps local rotation changes between two rest skeletons.
#[derive(Clone, Debug)]
pub struct Retargeter {
    mappings: Vec<Mapping>,
    source_rest: Vec<JointPose>,
    target_rest: Vec<JointPose>,
}

impl Retargeter {
    /// Map joints with identical, case-sensitive names. Unmatched target joints retain their rest pose.
    pub fn by_joint_name(source: &Skeleton, target: &Skeleton) -> Result<Self, String> {
        let indices: HashMap<&str, usize> = source
            .joints()
            .iter()
            .enumerate()
            .map(|(index, joint)| (joint.name.as_str(), index))
            .collect();
        let pairs: Vec<_> = target
            .joints()
            .iter()
            .enumerate()
            .filter_map(|(target, joint)| {
                indices
                    .get(joint.name.as_str())
                    .map(|&source| (source, target))
            })
            .collect();
        Self::new(source, target, &pairs)
    }

    pub fn mapped_joint_count(&self) -> usize {
        self.mappings.len()
    }

    /// Resolve explicit source and target names. Unknown names and duplicate targets are rejected.
    pub fn from_joint_names(
        source: &Skeleton,
        target: &Skeleton,
        names: &[(&str, &str)],
    ) -> Result<Self, String> {
        let indices = |skeleton: &Skeleton| -> HashMap<String, usize> {
            skeleton
                .joints()
                .iter()
                .enumerate()
                .map(|(i, j)| (j.name.clone(), i))
                .collect()
        };
        let source_names = indices(source);
        let target_names = indices(target);
        let pairs = names
            .iter()
            .map(|(s, t)| {
                Ok((
                    *source_names
                        .get(*s)
                        .ok_or_else(|| format!("Unknown source joint {s}"))?,
                    *target_names
                        .get(*t)
                        .ok_or_else(|| format!("Unknown target joint {t}"))?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::new(source, target, &pairs)
    }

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
                roots: source.joints()[s].parent.is_none() && target.joints()[t].parent.is_none(),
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

    /// Transfer one mapped root's translation in addition to rotations.
    /// `alignment` rotates source parent-space displacement into target parent space.
    pub fn apply_with_root_translation(
        &self,
        pose: &[JointPose],
        source_root: usize,
        target_root: usize,
        scale: f32,
        alignment: Rotation,
    ) -> Result<Vec<JointPose>, String> {
        if !scale.is_finite()
            || scale <= 0.
            || !self
                .mappings
                .iter()
                .any(|m| m.roots && m.source == source_root && m.target == target_root)
        {
            return Err("Invalid retarget root translation mapping or scale".into());
        }
        let mut output = self.apply(pose)?;
        let delta = std::array::from_fn(|i| {
            pose[source_root].translation[i] - self.source_rest[source_root].translation[i]
        });
        let rotated = JointPose {
            rotation: alignment,
            ..Default::default()
        }
        .affine()
        .vector(delta);
        output[target_root].translation = std::array::from_fn(|i| {
            self.target_rest[target_root].translation[i] + rotated[i] * scale
        });
        output[target_root].validate()?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Joint;
    #[test]
    fn name_mapping_matches_exact_names_and_keeps_unmatched_rest() {
        let source = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "arm".into(),
                parent: Some(0),
                rest: JointPose::default(),
            },
        ])
        .unwrap();
        let target = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "Arm".into(),
                parent: Some(0),
                rest: JointPose {
                    translation: [3., 0., 0.],
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        let map = Retargeter::by_joint_name(&source, &target).unwrap();
        assert_eq!(map.mapped_joint_count(), 1);
        let mut pose = source.rest_pose();
        pose[1].rotation = Rotation::from_xyzw([0., 0., 1., 1.]).unwrap();
        assert_eq!(map.apply(&pose).unwrap()[1], target.rest_pose()[1]);
        let other = Skeleton::new(vec![Joint {
            name: "other".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        assert!(Retargeter::by_joint_name(&source, &other).is_err());
    }
    #[test]
    fn explicit_names_map_differently_named_joints_and_reject_errors() {
        let source = Skeleton::new(vec![Joint {
            name: "hips".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let target = Skeleton::new(vec![Joint {
            name: "pelvis".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let map = Retargeter::from_joint_names(&source, &target, &[("hips", "pelvis")]).unwrap();
        let mut pose = source.rest_pose();
        pose[0].rotation = Rotation::from_xyzw([0., 1., 0., 1.]).unwrap();
        assert_eq!(map.apply(&pose).unwrap()[0].rotation, pose[0].rotation);
        assert!(Retargeter::from_joint_names(&source, &target, &[("missing", "pelvis")]).is_err());
        assert!(Retargeter::from_joint_names(&source, &target, &[("hips", "missing")]).is_err());
        assert!(Retargeter::from_joint_names(
            &source,
            &target,
            &[("hips", "pelvis"), ("hips", "pelvis")]
        )
        .is_err());
    }
    #[test]
    fn root_translation_scales_and_aligns_without_changing_default_retargeting() {
        let source = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose {
                translation: [1., 0., 0.],
                ..Default::default()
            },
        }])
        .unwrap();
        let target = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose {
                translation: [5., 0., 0.],
                ..Default::default()
            },
        }])
        .unwrap();
        let map = Retargeter::by_joint_name(&source, &target).unwrap();
        let mut pose = source.rest_pose();
        pose[0].translation[0] = 3.;
        assert_eq!(map.apply(&pose).unwrap()[0].translation, [5., 0., 0.]);
        let alignment = Rotation::between([1., 0., 0.], [0., 0., -1.]).unwrap();
        let result = map
            .apply_with_root_translation(&pose, 0, 0, 2., alignment)
            .unwrap();
        assert!((result[0].translation[0] - 5.).abs() < 1e-5);
        assert!((result[0].translation[2] + 4.).abs() < 1e-5);
        assert!(map
            .apply_with_root_translation(&pose, 0, 0, f32::NAN, alignment)
            .is_err());
        assert!(map
            .apply_with_root_translation(&pose, 1, 0, 1., alignment)
            .is_err());
    }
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
