use gana_core::{AnimationClip, JointPose, Skeleton};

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
        self.time = self.normalize(time, clip);
        Ok(())
    }
    fn normalize(&self, time: f64, clip: &AnimationClip) -> f64 {
        let duration = f64::from(clip.duration());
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
        let duration = f64::from(clip.duration());
        if self.mode == PlaybackMode::Once
            && ((self.speed > 0. && next >= duration) || (self.speed < 0. && next <= 0.))
        {
            self.playing = false;
        }
        self.time = self.normalize(next, clip);
        Ok(())
    }
    pub fn sample(
        &self,
        clip: &AnimationClip,
        skeleton: &Skeleton,
    ) -> Result<Vec<JointPose>, String> {
        clip.sample(skeleton, self.time as f32)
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
