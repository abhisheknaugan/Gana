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
#[derive(Clone)]
pub struct AnimationPoseLod {
    settings: PoseLodSettings,
    pose: Vec<JointPose>,
    tier: Option<usize>,
    skipped: u32,
    hysteresis: f32,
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
            hysteresis: 0.,
        })
    }

    /// Set a distance margin around each boundary to prevent rapid tier switching.
    pub fn set_hysteresis(&mut self, margin: f32) -> Result<(), String> {
        let [near, far] = self.settings.distances;
        if !margin.is_finite() || margin < 0. || margin >= near || margin * 2. >= far - near {
            return Err("Invalid animation LOD hysteresis".into());
        }
        self.hysteresis = margin;
        Ok(())
    }

    fn select_tier(&self, distance: f32) -> usize {
        let [near, far] = self.settings.distances;
        let h = self.hysteresis;
        match self.tier {
            Some(0) if distance < near + h => 0,
            Some(1) if distance < near - h => 0,
            Some(1) if distance < far + h => 1,
            Some(2) if distance >= far - h => 2,
            Some(2) if distance >= near - h => 1,
            _ if distance < near => 0,
            _ if distance < far => 1,
            _ => 2,
        }
    }

    pub fn reset(&mut self) {
        self.pose.clear();
        self.tier = None;
        self.skipped = 0;
    }

    pub fn pose(&self) -> &[JointPose] {
        &self.pose
    }

    /// Advance the sampling schedule without evaluating a pose.
    pub(crate) fn sample_due(&mut self, distance: f32) -> Result<bool, String> {
        let (tier, sample) = self.plan(distance)?;
        self.skipped = if sample { 0 } else { self.skipped + 1 };
        self.tier = Some(tier);
        Ok(sample)
    }

    fn plan(&self, distance: f32) -> Result<(usize, bool), String> {
        if !distance.is_finite() || distance < 0. {
            return Err("Invalid animation distance".into());
        }
        let tier = self.select_tier(distance);
        let sample = self.tier != Some(tier) || self.skipped >= self.settings.intervals[tier] - 1;
        Ok((tier, sample))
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
        let (_, sample) = self.plan(distance)?;
        let mut next = player.clone();
        let events = next.advance_with_events(elapsed, clip)?;
        let pose = if sample {
            Some(next.sample(clip, skeleton)?)
        } else {
            None
        };
        self.sample_due(distance)?;
        if let Some(pose) = pose {
            self.pose = pose;
        }
        *player = next;
        Ok((events, sample))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AnimationTrack, Interpolation, Joint, Keyframe, TrackProperty};

    #[test]
    fn hysteresis_retains_tiers_until_crossing_the_margin() {
        let mut lod = AnimationPoseLod::new(PoseLodSettings::default()).unwrap();
        lod.set_hysteresis(2.).unwrap();
        lod.tier = Some(0);
        assert_eq!(lod.select_tier(21.), 0);
        assert_eq!(lod.select_tier(22.), 1);
        lod.tier = Some(1);
        assert_eq!(lod.select_tier(19.), 1);
        assert_eq!(lod.select_tier(17.), 0);
        assert_eq!(lod.select_tier(61.), 1);
        assert_eq!(lod.select_tier(63.), 2);
        lod.tier = Some(2);
        assert_eq!(lod.select_tier(59.), 2);
        assert_eq!(lod.select_tier(57.), 1);
        assert_eq!(lod.select_tier(0.), 0);
        assert!(lod.set_hysteresis(f32::NAN).is_err());
        assert!(lod.set_hysteresis(25.).is_err());
    }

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
