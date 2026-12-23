use crate::{root_motion, RootMotion};
use gana_core::{AnimationClip, AnimationEvent, JointPose, Skeleton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackMode {
    Once,
    Loop,
}

#[derive(Clone, Debug)]
pub struct AnimationPlayer {
    time: f64,
    speed: f64,
    mode: PlaybackMode,
    playing: bool,
}

impl Default for AnimationPlayer {
    fn default() -> Self {
        Self {
            time: 0.,
            speed: 1.,
            mode: PlaybackMode::Loop,
            playing: true,
        }
    }
}

impl AnimationPlayer {
    pub fn time(&self) -> f64 {
        self.time
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }
    pub fn set_mode(&mut self, mode: PlaybackMode) {
        self.mode = mode;
    }
    pub fn set_speed(&mut self, speed: f64) -> Result<(), String> {
        if !speed.is_finite() {
            return Err("Invalid playback speed".into());
        }
        self.speed = speed;
        Ok(())
    }
    pub fn seek(&mut self, time: f64, clip: &AnimationClip) -> Result<(), String> {
        if !time.is_finite() {
            return Err("Invalid playback time".into());
        }
        self.time = self.normalize(time, f64::from(clip.duration()));
        Ok(())
    }
    fn normalize(&self, time: f64, duration: f64) -> f64 {
        if duration <= 0. {
            return 0.;
        }
        match self.mode {
            PlaybackMode::Once => time.clamp(0., duration),
            PlaybackMode::Loop => time.rem_euclid(duration),
        }
    }
    /// Advance by elapsed seconds. Negative speeds play backward.
    pub fn advance(&mut self, elapsed: f64, clip: &AnimationClip) -> Result<(), String> {
        self.advance_duration(elapsed, f64::from(clip.duration()))
    }
    pub(crate) fn seek_duration(&mut self, time: f64, duration: f64) -> Result<(), String> {
        if !time.is_finite() || !duration.is_finite() || duration < 0. {
            return Err("Invalid playback time or duration".into());
        }
        self.time = self.normalize(time, duration);
        Ok(())
    }
    fn advance_duration(&mut self, elapsed: f64, duration: f64) -> Result<(), String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid elapsed time".into());
        }
        if !self.playing {
            return Ok(());
        }
        let next = self.time + elapsed * self.speed;
        if !next.is_finite() {
            return Err("Playback time overflow".into());
        }
        if self.mode == PlaybackMode::Once
            && ((self.speed > 0. && next >= duration) || (self.speed < 0. && next <= 0.))
        {
            self.playing = false;
        }
        self.time = self.normalize(next, duration);
        Ok(())
    }
    pub fn sample(
        &self,
        clip: &AnimationClip,
        skeleton: &Skeleton,
    ) -> Result<Vec<JointPose>, String> {
        clip.sample(skeleton, self.time as f32)
    }

    /// Sample with the selected root's rigid transform held at the clip origin.
    /// Root displacement can then be applied to the character separately.
    pub fn sample_in_place(
        &self,
        clip: &AnimationClip,
        skeleton: &Skeleton,
        root: usize,
    ) -> Result<Vec<JointPose>, String> {
        if skeleton
            .joints()
            .get(root)
            .is_none_or(|joint| joint.parent.is_some())
        {
            return Err("Invalid root motion joint".into());
        }
        let origin = clip.sample_joint(skeleton, root, 0.)?;
        let mut pose = self.sample(clip, skeleton)?;
        pose[root].translation = origin.translation;
        pose[root].rotation = origin.rotation;
        Ok(pose)
    }

    /// Advance playback and return rigid root displacement and crossed events.
    /// The player is unchanged if either extraction or event traversal fails.
    pub fn advance_with_root_motion(
        &mut self,
        elapsed: f64,
        clip: &AnimationClip,
        skeleton: &Skeleton,
        root: usize,
    ) -> Result<(RootMotion, Vec<AnimationEvent>), String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid elapsed time".into());
        }
        let end = if self.playing {
            self.time + elapsed * self.speed
        } else {
            self.time
        };
        if !end.is_finite() {
            return Err("Playback time overflow".into());
        }
        let motion = root_motion(
            clip,
            skeleton,
            root,
            self.time,
            end,
            self.mode == PlaybackMode::Loop,
        )?;
        let mut next = self.clone();
        let events = next.advance_with_events(elapsed, clip)?;
        *self = next;
        Ok((motion, events))
    }

    /// Advance and return events crossed in playback order. The departure
    /// endpoint is excluded and the arrival endpoint is included.
    pub fn advance_with_events(
        &mut self,
        elapsed: f64,
        clip: &AnimationClip,
    ) -> Result<Vec<AnimationEvent>, String> {
        self.advance_with_events_duration(elapsed, clip, f64::from(clip.duration()))
    }
    pub(crate) fn advance_with_events_duration(
        &mut self,
        elapsed: f64,
        clip: &AnimationClip,
        duration: f64,
    ) -> Result<Vec<AnimationEvent>, String> {
        if !duration.is_finite() || duration < f64::from(clip.duration()) {
            return Err("Invalid animation duration".into());
        }
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid elapsed time".into());
        }
        let next = self.time + elapsed * self.speed;
        if !next.is_finite() {
            return Err("Playback time overflow".into());
        }
        if !self.playing || clip.events().is_empty() || duration <= 0. || next == self.time {
            self.advance_duration(elapsed, duration)?;
            return Ok(Vec::new());
        }
        let end = if self.mode == PlaybackMode::Once {
            next.clamp(0., duration)
        } else {
            next
        };
        let lo = self.time.min(end);
        let hi = self.time.max(end);
        let (first, last) = if self.mode == PlaybackMode::Loop {
            let first = (lo / duration).floor() - 1.;
            let last = (hi / duration).floor();
            if last - first > 4096. || first.abs() > 1e12 || last.abs() > 1e12 {
                return Err("Too many animation event cycles".into());
            }
            (first as i64, last as i64)
        } else {
            (0, 0)
        };
        let forward = end > self.time;
        let mut hits = Vec::new();
        for cycle in first..=last {
            let base = cycle as f64 * duration;
            let events = clip.events();
            let start = events.partition_point(|e| {
                let at = base + f64::from(e.time);
                if forward {
                    at <= self.time
                } else {
                    at < end
                }
            });
            let stop = events.partition_point(|e| {
                let at = base + f64::from(e.time);
                if forward {
                    at <= end
                } else {
                    at < self.time
                }
            });
            for (index, event) in events.iter().enumerate().take(stop).skip(start) {
                if hits.len() >= 65_536 {
                    return Err("Too many animation events".into());
                }
                hits.push((base + f64::from(event.time), index));
            }
        }
        hits.sort_by(|a, b| {
            let order = a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
            if forward {
                order
            } else {
                order.reverse()
            }
        });
        self.advance_duration(elapsed, duration)?;
        Ok(hits
            .into_iter()
            .map(|(_, i)| clip.events()[i].clone())
            .collect())
    }
}

/// Blend local poses with an optional per-joint mask in [0, 1].
pub fn blend_poses(
    a: &[JointPose],
    b: &[JointPose],
    weight: f32,
    mask: Option<&[f32]>,
) -> Result<Vec<JointPose>, String> {
    if a.len() != b.len()
        || mask.is_some_and(|m| m.len() != a.len())
        || !weight.is_finite()
        || !(0. ..=1.).contains(&weight)
        || mask.is_some_and(|m| m.iter().any(|v| !v.is_finite() || !(0. ..=1.).contains(v)))
    {
        return Err("Invalid pose blend".into());
    }
    a.iter()
        .zip(b)
        .enumerate()
        .map(|(i, (&x, &y))| {
            x.validate()?;
            y.validate()?;
            let pose = x.blend(y, weight * mask.map_or(1., |m| m[i]));
            pose.validate()?;
            Ok(pose)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AnimationTrack, Interpolation, Keyframe, TrackProperty};
    fn clip() -> AnimationClip {
        let t = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0.; 4]),
                Keyframe::new(2., [2., 0., 0., 0.]),
            ],
        )
        .unwrap();
        AnimationClip::new("test".into(), 1, vec![t]).unwrap()
    }
    #[test]
    fn in_place_sampling_preserves_origin_scale_and_child_motion() {
        use gana_core::Joint;
        let rig = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "child".into(),
                parent: Some(0),
                rest: JointPose::default(),
            },
        ])
        .unwrap();
        let track = |joint, property, a, b| {
            AnimationTrack::new(
                joint,
                property,
                Interpolation::Linear,
                vec![Keyframe::new(0., a), Keyframe::new(2., b)],
            )
            .unwrap()
        };
        let clip = AnimationClip::new(
            "walk".into(),
            2,
            vec![
                track(
                    0,
                    TrackProperty::Translation,
                    [3., 0., 0., 0.],
                    [7., 0., 0., 0.],
                ),
                track(0, TrackProperty::Scale, [1., 1., 1., 0.], [3., 3., 3., 0.]),
                track(1, TrackProperty::Translation, [0.; 4], [0., 2., 0., 0.]),
            ],
        )
        .unwrap();
        let mut player = AnimationPlayer::default();
        player.seek(1., &clip).unwrap();
        let pose = player.sample_in_place(&clip, &rig, 0).unwrap();
        assert_eq!(pose[0].translation, [3., 0., 0.]);
        assert_eq!(pose[0].scale, [2.; 3]);
        assert_eq!(pose[1].translation, [0., 1., 0.]);
        assert!(player.sample_in_place(&clip, &rig, 1).is_err());
        assert!(player.sample_in_place(&clip, &rig, 2).is_err());
    }
    #[test]
    fn root_motion_advances_with_events_and_rolls_back_on_error() {
        use gana_core::{AnimationEvent, Joint};
        let rig = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let clip = clip()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let mut player = AnimationPlayer::default();
        player.seek(1.5, &clip).unwrap();
        let (motion, events) = player.advance_with_root_motion(1., &clip, &rig, 0).unwrap();
        assert_eq!(motion.translation, [1., 0., 0.]);
        assert_eq!(events[0].name, "step");
        assert_eq!(player.time(), 0.5);
        assert!(player.advance_with_root_motion(1., &clip, &rig, 1).is_err());
        assert_eq!(player.time(), 0.5);
        player.set_speed(-1.).unwrap();
        let (reverse, _) = player.advance_with_root_motion(1., &clip, &rig, 0).unwrap();
        assert_eq!(reverse.translation, [-1., 0., 0.]);
        player.set_playing(false);
        let (paused, events) = player.advance_with_root_motion(1., &clip, &rig, 0).unwrap();
        assert_eq!(paused.translation, [0.; 3]);
        assert!(events.is_empty());
    }

    #[test]
    fn once_root_motion_stops_at_the_clip_endpoint() {
        let rig = Skeleton::new(vec![gana_core::Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let clip = clip();
        let mut player = AnimationPlayer::default();
        player.set_mode(PlaybackMode::Once);
        player.seek(1.5, &clip).unwrap();
        let (motion, _) = player
            .advance_with_root_motion(10., &clip, &rig, 0)
            .unwrap();
        assert_eq!(motion.translation, [0.5, 0., 0.]);
        assert_eq!(player.time(), 2.);
        assert!(!player.playing());
    }
    #[test]
    fn events_follow_loops_and_reverse_without_duplicate_endpoints() {
        let c = clip()
            .with_events(vec![
                AnimationEvent {
                    time: 0.,
                    name: "start".into(),
                },
                AnimationEvent {
                    time: 1.,
                    name: "step".into(),
                },
            ])
            .unwrap();
        let mut p = AnimationPlayer::default();
        let names =
            |events: Vec<AnimationEvent>| events.into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(
            names(p.advance_with_events(3., &c).unwrap()),
            ["step", "start", "step"]
        );
        p.set_speed(-1.).unwrap();
        assert_eq!(
            names(p.advance_with_events(2., &c).unwrap()),
            ["start", "step"]
        );
        assert!(p.advance_with_events(100_000., &c).is_err());
        assert_eq!(p.time(), 1.);
    }
    #[test]
    fn loops_reverse_and_clamps_once() {
        let c = clip();
        let mut p = AnimationPlayer::default();
        p.advance(5., &c).unwrap();
        assert_eq!(p.time(), 1.);
        p.set_speed(-1.).unwrap();
        p.advance(2., &c).unwrap();
        assert_eq!(p.time(), 1.);
        p.set_mode(PlaybackMode::Once);
        p.advance(3., &c).unwrap();
        assert_eq!(p.time(), 0.);
        assert!(!p.playing());
        assert!(p.advance(f64::NAN, &c).is_err());
    }
    #[test]
    fn masked_blend_keeps_unselected_joints() {
        let a = [JointPose::default(); 2];
        let b = [JointPose {
            translation: [4., 0., 0.],
            ..Default::default()
        }; 2];
        let p = blend_poses(&a, &b, 0.5, Some(&[0., 1.])).unwrap();
        assert_eq!(p[0], a[0]);
        assert_eq!(p[1].translation[0], 2.);
        assert!(blend_poses(&a, &b, 1., Some(&[f32::NAN, 1.])).is_err());
    }
}
