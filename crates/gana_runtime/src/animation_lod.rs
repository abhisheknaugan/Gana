use crate::AnimationPlayer;
use gana_core::{AnimationClip, AnimationEvent, JointPose, Skeleton};

/// Pose sampling intervals in frames. Animation time and events still advance every update.
#[derive(Clone, Copy, Debug)]
pub struct PoseLodSettings {
    pub distances: [f32; 2],
    pub intervals: [u32; 3],
}

impl Default for PoseLodSettings {
    fn default() -> Self {
        Self {
            distances: [20., 60.],
            intervals: [1, 2, 4],
        }
    }
}

/// Per-character pose cache. Reset it when replacing the clip or skeleton.
pub struct AnimationPoseLod {
    settings: PoseLodSettings,
    pose: Vec<JointPose>,
    tier: Option<usize>,
    skipped: u32,
}

impl AnimationPoseLod {
    pub fn new(settings: PoseLodSettings) -> Result<Self, String> {
        if !settings.distances.iter().all(|v| v.is_finite() && *v > 0.)
            || settings.distances[0] >= settings.distances[1]
            || settings.intervals.contains(&0)
        {
            return Err("Invalid animation pose LOD settings".into());
        }
        Ok(Self {
            settings,
            pose: Vec::new(),
            tier: None,
            skipped: 0,
        })
    }

    pub fn reset(&mut self) {
        self.pose.clear();
        self.tier = None;
        self.skipped = 0;
    }

    pub fn pose(&self) -> &[JointPose] {
        &self.pose
    }

    /// Returns crossed events and whether the cached pose was sampled this frame.
    pub fn update(
        &mut self,
        player: &mut AnimationPlayer,
        clip: &AnimationClip,
        skeleton: &Skeleton,
        elapsed: f64,
        distance: f32,
    ) -> Result<(Vec<AnimationEvent>, bool), String> {
        if !distance.is_finite() || distance < 0. {
            return Err("Invalid animation distance".into());
        }
        let tier = if distance < self.settings.distances[0] {
            0
        } else if distance < self.settings.distances[1] {
            1
        } else {
            2
        };
        let mut next = player.clone();
        let events = next.advance_with_events(elapsed, clip)?;
        let sample = self.tier != Some(tier) || self.skipped >= self.settings.intervals[tier] - 1;
        if sample {
            self.pose = next.sample(clip, skeleton)?;
            self.skipped = 0;
        } else {
            self.skipped += 1;
        }
        self.tier = Some(tier);
        *player = next;
        Ok((events, sample))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AnimationTrack, Interpolation, Joint, Keyframe, TrackProperty};

    #[test]
    fn skips_pose_work_without_losing_events_and_resamples_on_tier_change() {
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
                Keyframe::new(2., [2., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("walk".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let mut player = AnimationPlayer::default();
        let mut lod = AnimationPoseLod::new(PoseLodSettings::default()).unwrap();
        assert!(
            lod.update(&mut player, &clip, &skeleton, 0.25, 100.)
                .unwrap()
                .1
        );
        let (events, sampled) = lod
            .update(&mut player, &clip, &skeleton, 0.25, 100.)
            .unwrap();
        assert_eq!(events[0].name, "step");
        assert!(!sampled);
        assert!(lod.update(&mut player, &clip, &skeleton, 0., 1.).unwrap().1);
        assert!(lod
            .update(&mut player, &clip, &skeleton, 0., f32::NAN)
            .is_err());
    }
}
