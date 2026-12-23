use gana_core::{
    AnimationClip, AnimationTrack, JointPose, Keyframe, Rotation, Skeleton, TrackProperty,
};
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
    /// Retarget rotations and one mapped root's translation, including cubic tangents.
    pub fn retarget_clip_with_root_translation(
        &self,
        clip: &AnimationClip,
        source_root: usize,
        target_root: usize,
        scale: f32,
        alignment: Rotation,
    ) -> Result<AnimationClip, String> {
        if !scale.is_finite()
            || scale <= 0.
            || !self
                .mappings
                .iter()
                .any(|m| m.roots && m.source == source_root && m.target == target_root)
        {
            return Err("Invalid retarget root translation mapping or scale".into());
        }
        let base = self.retarget_clip(clip)?;
        let mut tracks: Vec<_> = base
            .tracks()
            .iter()
            .filter(|t| !(t.joint() == target_root && t.property() == TrackProperty::Translation))
            .cloned()
            .collect();
        let source = clip
            .tracks()
            .iter()
            .find(|t| t.joint() == source_root && t.property() == TrackProperty::Translation);
        if let Some(source) = source {
            let rotate = |v: [f32; 4]| {
                alignment
                    .rotate_vector([v[0], v[1], v[2]])
                    .map(|n| n * scale)
            };
            let keys = source
                .keys()
                .iter()
                .map(|key| {
                    let delta = std::array::from_fn(|i| {
                        key.value[i] - self.source_rest[source_root].translation[i]
                    });
                    let delta = alignment.rotate_vector(delta).map(|n| n * scale);
                    let value: [f32; 3] = std::array::from_fn(|i| {
                        self.target_rest[target_root].translation[i] + delta[i]
                    });
                    let incoming = rotate(key.incoming);
                    let outgoing = rotate(key.outgoing);
                    Keyframe {
                        time: key.time,
                        value: [value[0], value[1], value[2], 0.],
                        incoming: [incoming[0], incoming[1], incoming[2], 0.],
                        outgoing: [outgoing[0], outgoing[1], outgoing[2], 0.],
                    }
                })
                .collect();
            tracks.push(AnimationTrack::new(
                target_root,
                TrackProperty::Translation,
                source.interpolation(),
                keys,
            )?);
        }
        let end = tracks
            .iter()
            .filter_map(|t| t.keys().last().map(|k| k.time))
            .fold(0., f32::max);
        if tracks.is_empty() || end < clip.duration() {
            let [x, y, z] = self.target_rest[target_root].scale;
            let value = [x, y, z, 0.];
            let mut keys = vec![Keyframe::new(0., value)];
            if clip.duration() > 0. {
                keys.push(Keyframe::new(clip.duration(), value));
            }
            tracks.push(AnimationTrack::new(
                target_root,
                TrackProperty::Scale,
                gana_core::Interpolation::Step,
                keys,
            )?);
        }
        AnimationClip::new(clip.name.clone(), self.target_rest.len(), tracks)?
            .with_events(clip.events().to_vec())
    }
    /// Retarget rotation channels while preserving key times, interpolation and cubic tangents.
    /// Target translations and scales remain at rest. Root motion can be transferred separately.
    pub fn retarget_clip(&self, clip: &AnimationClip) -> Result<AnimationClip, String> {
        if clip.joint_count() != self.source_rest.len() {
            return Err("Retarget clip skeleton size mismatch".into());
        }
        // Left and right multiplication are linear on quaternion components, including tangents.
        let multiply = |[x, y, z, w]: [f32; 4], [a, b, c, d]: [f32; 4]| {
            [
                w * a + x * d + y * c - z * b,
                w * b - x * c + y * d + z * a,
                w * c + x * b - y * a + z * d,
                w * d - x * a - y * b - z * c,
            ]
        };
        let mut tracks = Vec::new();
        for mapping in &self.mappings {
            let Some(source) = clip
                .tracks()
                .iter()
                .find(|t| t.joint() == mapping.source && t.property() == TrackProperty::Rotation)
            else {
                continue;
            };
            let left = self.target_rest[mapping.target]
                .rotation
                .compose(mapping.basis)
                .compose(self.source_rest[mapping.source].rotation.inverse())
                .xyzw();
            let right = mapping.basis.inverse().xyzw();
            let transform = |q| multiply(multiply(left, q), right);
            let keys = source
                .keys()
                .iter()
                .map(|key| Keyframe {
                    time: key.time,
                    value: transform(key.value),
                    incoming: transform(key.incoming),
                    outgoing: transform(key.outgoing),
                })
                .collect();
            tracks.push(AnimationTrack::new(
                mapping.target,
                TrackProperty::Rotation,
                source.interpolation(),
                keys,
            )?);
        }
        let duration = clip.duration();
        let rotation_end = tracks
            .iter()
            .filter_map(|t| t.keys().last().map(|k| k.time))
            .fold(0., f32::max);
        if tracks.is_empty() || rotation_end < duration {
            // A constant translation channel preserves the source duration without changing the target proportions.
            let joint = self.mappings[0].target;
            let [x, y, z] = self.target_rest[joint].translation;
            let value = [x, y, z, 0.];
            let mut keys = vec![Keyframe::new(0., value)];
            if duration > 0. {
                keys.push(Keyframe::new(duration, value));
            }
            tracks.push(AnimationTrack::new(
                joint,
                TrackProperty::Translation,
                gana_core::Interpolation::Step,
                keys,
            )?);
        }
        AnimationClip::new(clip.name.clone(), self.target_rest.len(), tracks)?
            .with_events(clip.events().to_vec())
    }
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
    fn retarget_clip_preserves_cubic_motion_events_and_duration() {
        use gana_core::{AnimationEvent, Interpolation};
        let source_rest = Rotation::from_xyzw([0.3, 0., 0., 1.]).unwrap();
        let target_rest = Rotation::from_xyzw([0., 0.4, 0., 1.]).unwrap();
        let make = |name: &str, rotation, translation| {
            Skeleton::new(vec![Joint {
                name: name.into(),
                parent: None,
                rest: JointPose {
                    rotation,
                    translation,
                    ..Default::default()
                },
            }])
            .unwrap()
        };
        let source = make("source", source_rest, [0.; 3]);
        let target = make("target", target_rest, [3., 0., 0.]);
        let mut first = Keyframe::new(0., source_rest.xyzw());
        first.outgoing = [0., 0.1, 0., 0.];
        let rotation = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Cubic,
            vec![
                first,
                Keyframe::new(
                    1.,
                    source_rest
                        .compose(Rotation::from_xyzw([0., 0., 0.5, 1.]).unwrap())
                        .xyzw(),
                ),
            ],
        )
        .unwrap();
        let mut translation_start = Keyframe::new(0., [0.; 4]);
        translation_start.outgoing = [0.4, 0.1, 0., 0.];
        let translation = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Cubic,
            vec![translation_start, Keyframe::new(2., [2., 0., 0., 0.])],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![rotation, translation])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 1.5,
                name: "step".into(),
            }])
            .unwrap();
        let map = Retargeter::new(&source, &target, &[(0, 0)]).unwrap();
        let result = map.retarget_clip(&clip).unwrap();
        let alignment = Rotation::from_xyzw([0., 0., 1., 1.]).unwrap();
        let translated = map
            .retarget_clip_with_root_translation(&clip, 0, 0, 2., alignment)
            .unwrap();
        assert!(map
            .retarget_clip_with_root_translation(&clip, 0, 0, f32::NAN, alignment)
            .is_err());
        assert_eq!(result.duration(), 2.);
        assert_eq!(result.events(), clip.events());
        assert_eq!(result.tracks()[0].interpolation(), Interpolation::Cubic);
        for time in [0., 0.25, 0.7, 1., 1.5, 2.] {
            let expected = map.apply(&clip.sample(&source, time).unwrap()).unwrap()[0];
            let actual = result.sample(&target, time).unwrap()[0];
            let dot: f32 = expected
                .rotation
                .xyzw()
                .iter()
                .zip(actual.rotation.xyzw())
                .map(|(a, b)| a * b)
                .sum();
            assert!(dot.abs() > 0.99999);
            assert_eq!(actual.translation, target.rest_pose()[0].translation);
            let expected = map
                .apply_with_root_translation(
                    &clip.sample(&source, time).unwrap(),
                    0,
                    0,
                    2.,
                    alignment,
                )
                .unwrap()[0];
            let actual = translated.sample(&target, time).unwrap()[0];
            assert!(actual
                .translation
                .iter()
                .zip(expected.translation)
                .all(|(a, b)| (a - b).abs() < 1e-5));
        }
    }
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
