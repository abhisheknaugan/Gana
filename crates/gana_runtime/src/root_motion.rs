use gana_core::{AnimationClip, JointPose, Rotation, Skeleton};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RootMotion {
    pub translation: [f32; 3],
    pub rotation: Rotation,
}

impl RootMotion {
    /// Rotate the local displacement into a caller-provided world orientation.
    pub fn world_translation(self, facing: Rotation) -> [f32; 3] {
        JointPose {
            rotation: facing,
            ..Default::default()
        }
        .affine()
        .vector(self.translation)
    }

    fn from_pose(p: JointPose) -> Self {
        Self {
            translation: p.translation,
            rotation: p.rotation,
        }
    }
    fn rotate(self, v: [f32; 3]) -> [f32; 3] {
        JointPose {
            rotation: self.rotation,
            ..Default::default()
        }
        .affine()
        .vector(v)
    }
    fn compose(self, child: Self) -> Self {
        let p = self.rotate(child.translation);
        Self {
            translation: std::array::from_fn(|i| self.translation[i] + p[i]),
            rotation: self.rotation.compose(child.rotation),
        }
    }
    fn inverse(self) -> Self {
        let inverse = Self {
            translation: [0.; 3],
            rotation: self.rotation.inverse(),
        };
        Self {
            translation: inverse.rotate(self.translation.map(|v| -v)),
            ..inverse
        }
    }
    fn power(self, exponent: i64) -> Self {
        let mut base = if exponent < 0 { self.inverse() } else { self };
        let mut n = exponent.unsigned_abs();
        let mut result = Self::default();
        while n > 0 {
            if n & 1 != 0 {
                result = result.compose(base);
            }
            n >>= 1;
            if n > 0 {
                base = base.compose(base);
            }
        }
        result
    }
}

/// Extract the rigid root displacement between two unwrapped clip times.
/// Looping includes the complete translation and rotation of each crossed cycle.
pub fn root_motion(
    clip: &AnimationClip,
    skeleton: &Skeleton,
    root: usize,
    from: f64,
    to: f64,
    looping: bool,
) -> Result<RootMotion, String> {
    if !from.is_finite()
        || !to.is_finite()
        || skeleton
            .joints()
            .get(root)
            .is_none_or(|j| j.parent.is_some())
    {
        return Err("Invalid root motion request".into());
    }
    let duration = f64::from(clip.duration());
    if duration <= 0. {
        return Ok(RootMotion::default());
    }
    let sample = |time: f64| -> Result<RootMotion, String> {
        Ok(RootMotion::from_pose(clip.sample_joint(
            skeleton,
            root,
            time as f32,
        )?))
    };
    let origin = sample(0.)?.inverse();
    let cycle = origin.compose(sample(duration)?);
    let at = |time: f64| -> Result<RootMotion, String> {
        if !looping {
            return Ok(origin.compose(sample(time.clamp(0., duration))?));
        }
        let turns = (time / duration).floor();
        if turns.abs() > 1e9 {
            return Err("Too many root motion cycles".into());
        }
        let phase = time.rem_euclid(duration);
        Ok(cycle
            .power(turns as i64)
            .compose(origin.compose(sample(phase)?)))
    };
    if from == to {
        at(from)?;
        return Ok(RootMotion::default());
    }
    let delta = at(from)?.inverse().compose(at(to)?);
    if !delta.translation.iter().all(|v| v.is_finite()) {
        return Err("Root motion overflow".into());
    }
    Ok(delta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AnimationTrack, Interpolation, Joint, Keyframe, TrackProperty};
    #[test]
    fn root_translation_rotates_into_actor_facing() {
        let facing = Rotation::between([1., 0., 0.], [0., 0., -1.]).unwrap();
        let motion = RootMotion {
            translation: [2., 0., 0.],
            ..Default::default()
        };
        let world = motion.world_translation(facing);
        assert!(world[0].abs() < 1e-5 && world[1].abs() < 1e-5 && (world[2] + 2.).abs() < 1e-5);
    }
    #[test]
    fn turning_loops_compose_translation_in_rotated_frames() {
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let track = |property, end| {
            AnimationTrack::new(
                0,
                property,
                Interpolation::Linear,
                vec![
                    Keyframe::new(
                        0.,
                        match property {
                            TrackProperty::Rotation => [0., 0., 0., 1.],
                            _ => [0.; 4],
                        },
                    ),
                    Keyframe::new(1., end),
                ],
            )
            .unwrap()
        };
        let clip = AnimationClip::new(
            "turning walk".into(),
            1,
            vec![
                track(TrackProperty::Translation, [1., 0., 0., 0.]),
                track(TrackProperty::Rotation, [0., half, 0., half]),
            ],
        )
        .unwrap();
        let forward = root_motion(&clip, &skeleton, 0, 0., 2., true).unwrap();
        assert!((forward.translation[0] - 1.).abs() < 1e-5);
        assert!((forward.translation[2] + 1.).abs() < 1e-5);
        let reverse = root_motion(&clip, &skeleton, 0, 2., 0., true).unwrap();
        let identity = forward.compose(reverse);
        assert!(identity.translation.iter().all(|v| v.abs() < 1e-5));
        assert!((identity.rotation.xyzw()[3].abs() - 1.).abs() < 1e-5);
    }
    #[test]
    fn stationary_rotated_root_has_exact_identity_motion() {
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0., 0., 0., 1.]),
                Keyframe::new(2., [0., 0.7, 0., 0.7]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track]).unwrap();
        assert_eq!(
            root_motion(&clip, &skeleton, 0, 0.7, 0.7, true).unwrap(),
            RootMotion::default()
        );
        assert!(root_motion(&clip, &skeleton, 0, 1e20, 1e20, true).is_err());
    }
    #[test]
    fn extracts_forward_reverse_and_wrapped_translation() {
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0.; 4]),
                Keyframe::new(2., [4., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("walk".into(), 1, vec![track]).unwrap();
        assert_eq!(
            root_motion(&clip, &skeleton, 0, 1.5, 4.5, true)
                .unwrap()
                .translation,
            [6., 0., 0.]
        );
        assert_eq!(
            root_motion(&clip, &skeleton, 0, 4.5, 1.5, true)
                .unwrap()
                .translation,
            [-6., 0., 0.]
        );
        assert_eq!(
            root_motion(&clip, &skeleton, 0, 1.5, 4.5, false)
                .unwrap()
                .translation,
            [1., 0., 0.]
        );
    }
}
