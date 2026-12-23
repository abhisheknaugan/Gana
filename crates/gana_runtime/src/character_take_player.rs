use crate::{AnimationPlayer, PlaybackMode};
use gana_core::{AnimationEvent, CharacterTake, CharacterTakePose, Skeleton};

/// Playback for a combined skeletal and facial take.
#[derive(Clone, Debug, Default)]
pub struct CharacterTakePlayer {
    player: AnimationPlayer,
}

impl CharacterTakePlayer {
    pub fn time(&self) -> f64 {
        self.player.time()
    }
    pub fn playing(&self) -> bool {
        self.player.playing()
    }
    pub fn set_playing(&mut self, playing: bool) {
        self.player.set_playing(playing);
    }
    pub fn set_mode(&mut self, mode: PlaybackMode) {
        self.player.set_mode(mode);
    }
    pub fn set_speed(&mut self, speed: f64) -> Result<(), String> {
        self.player.set_speed(speed)
    }

    pub fn seek(&mut self, time: f64, take: &CharacterTake) -> Result<(), String> {
        self.player.seek_duration(time, f64::from(take.duration()))
    }

    pub fn sample(
        &self,
        take: &CharacterTake,
        skeleton: &Skeleton,
        rest: &[f32],
    ) -> Result<CharacterTakePose, String> {
        take.sample(skeleton, rest, self.time() as f32)
    }

    /// Advance events and sample both tracks atomically.
    pub fn advance(
        &mut self,
        elapsed: f64,
        take: &CharacterTake,
        skeleton: &Skeleton,
        rest: &[f32],
    ) -> Result<(CharacterTakePose, Vec<AnimationEvent>), String> {
        let mut next = self.clone();
        let events = next.player.advance_with_events_duration(
            elapsed,
            &take.skeletal,
            f64::from(take.duration()),
        )?;
        let pose = next.sample(take, skeleton, rest)?;
        *self = next;
        Ok((pose, events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{
        AnimationClip, AnimationTrack, Interpolation, Joint, JointPose, Keyframe, MorphAnimation,
        MorphKey, TrackProperty,
    };

    #[test]
    fn combined_player_loops_at_longer_track_and_rolls_back_errors() {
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
                Keyframe::new(1., [1., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let skeletal = AnimationClip::new("walk".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let key = |time, value| MorphKey {
            time,
            values: vec![value],
            incoming: vec![0.],
            outgoing: vec![0.],
        };
        let morph = MorphAnimation::new(
            "face".into(),
            Interpolation::Linear,
            vec![key(0., 0.), key(2., 1.)],
            1,
        )
        .unwrap();
        let take = CharacterTake {
            skeletal,
            morph: Some(morph),
        };
        let mut player = CharacterTakePlayer::default();
        let (pose, events) = player.advance(1.5, &take, &skeleton, &[0.]).unwrap();
        assert_eq!(events[0].name, "step");
        assert_eq!(pose.joints[0].translation[0], 1.);
        assert_eq!(pose.morph_weights, [0.75]);
        assert!(player.advance(0.25, &take, &skeleton, &[]).is_err());
        assert_eq!(player.time(), 1.5);
        let (_, events) = player.advance(1.1, &take, &skeleton, &[0.]).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].name, "step");
        assert!((player.time() - 0.6).abs() < 1e-8);
    }
}
