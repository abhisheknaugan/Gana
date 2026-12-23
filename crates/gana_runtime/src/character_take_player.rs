use crate::{
    morph_and_skin_vertices, AnimationPlayer, AnimationPoseLod, PlaybackMode, PoseLodSettings,
    SkinnedVertices,
};
use gana_core::{
    AnimationEvent, CharacterTake, CharacterTakePose, MorphTarget, Skeleton, SkinWeights,
};

pub struct CharacterDeformInput<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub targets: &'a [MorphTarget],
    pub skin_weights: &'a [SkinWeights],
    pub rest_weights: &'a [f32],
}

pub struct DeformedCharacterFrame {
    pub pose: CharacterTakePose,
    pub vertices: SkinnedVertices,
    pub events: Vec<AnimationEvent>,
}

/// Distance-based sampling for a combined take. Reset when replacing the take or rig.
#[derive(Clone)]
pub struct CharacterTakeLod {
    schedule: AnimationPoseLod,
    pose: Option<CharacterTakePose>,
}

impl CharacterTakeLod {
    pub fn new(settings: PoseLodSettings) -> Result<Self, String> {
        Ok(Self {
            schedule: AnimationPoseLod::new(settings)?,
            pose: None,
        })
    }

    pub fn set_hysteresis(&mut self, margin: f32) -> Result<(), String> {
        self.schedule.set_hysteresis(margin)
    }

    pub fn reset(&mut self) {
        self.schedule.reset();
        self.pose = None;
    }

    /// Events advance every frame even when the last sampled pose is reused.
    pub fn update(
        &mut self,
        player: &mut CharacterTakePlayer,
        elapsed: f64,
        distance: f32,
        take: &CharacterTake,
        skeleton: &Skeleton,
        rest: &[f32],
    ) -> Result<(&CharacterTakePose, Vec<AnimationEvent>, bool), String> {
        let mut schedule = self.schedule.clone();
        let sample = schedule.sample_due(distance)?;
        let mut next = player.clone();
        let events = next.player.advance_with_events_duration(
            elapsed,
            &take.skeletal,
            f64::from(take.duration()),
        )?;
        let pose = if sample {
            Some(next.sample(take, skeleton, rest)?)
        } else {
            None
        };
        self.schedule = schedule;
        if let Some(pose) = pose {
            self.pose = Some(pose);
        }
        *player = next;
        Ok((self.pose.as_ref().unwrap(), events, sample))
    }
}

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

    /// Advance and deform a mesh as one transaction, applying morphs before skinning.
    pub fn advance_deformed(
        &mut self,
        elapsed: f64,
        take: &CharacterTake,
        skeleton: &Skeleton,
        mesh: CharacterDeformInput<'_>,
    ) -> Result<DeformedCharacterFrame, String> {
        let mut next = self.clone();
        let (pose, events) = next.advance(elapsed, take, skeleton, mesh.rest_weights)?;
        let vertices = morph_and_skin_vertices(
            mesh.positions,
            mesh.normals,
            mesh.targets,
            &pose.morph_weights,
            mesh.skin_weights,
            &skeleton.skin_matrices(&pose.joints)?,
        )?;
        *self = next;
        Ok(DeformedCharacterFrame {
            pose,
            vertices,
            events,
        })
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
    fn combined_deformation_applies_morph_before_skin_and_rolls_back() {
        use gana_core::{MorphDelta, MorphTarget};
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
                Keyframe::new(1., [2., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let key = |time, value| MorphKey {
            time,
            values: vec![value],
            incoming: vec![0.],
            outgoing: vec![0.],
        };
        let take = CharacterTake {
            skeletal: AnimationClip::new("move".into(), 1, vec![track]).unwrap(),
            morph: Some(
                MorphAnimation::new(
                    "face".into(),
                    Interpolation::Linear,
                    vec![key(0., 0.), key(1., 1.)],
                    1,
                )
                .unwrap(),
            ),
        };
        let targets = [MorphTarget::new(
            "stretch".into(),
            1,
            vec![MorphDelta {
                vertex: 0,
                position: [0., 2., 0.],
                normal: [0.; 3],
            }],
        )
        .unwrap()];
        let skin = [SkinWeights::new([0; 4], [1., 0., 0., 0.], 1).unwrap()];
        let mut player = CharacterTakePlayer::default();
        let frame = player
            .advance_deformed(
                0.5,
                &take,
                &skeleton,
                CharacterDeformInput {
                    positions: &[[0.; 3]],
                    normals: &[[0., 1., 0.]],
                    targets: &targets,
                    skin_weights: &skin,
                    rest_weights: &[0.],
                },
            )
            .unwrap();
        assert_eq!(frame.vertices.positions[0], [1., 1., 0.]);
        assert!(player
            .advance_deformed(
                0.25,
                &take,
                &skeleton,
                CharacterDeformInput {
                    positions: &[],
                    normals: &[],
                    targets: &targets,
                    skin_weights: &skin,
                    rest_weights: &[0.],
                }
            )
            .is_err());
        assert_eq!(player.time(), 0.5);
    }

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

    #[test]
    fn combined_lod_keeps_events_and_resamples_on_tier_change() {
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
        let take = CharacterTake {
            skeletal,
            morph: Some(
                MorphAnimation::new(
                    "face".into(),
                    Interpolation::Linear,
                    vec![key(0., 0.), key(2., 1.)],
                    1,
                )
                .unwrap(),
            ),
        };
        let mut player = CharacterTakePlayer::default();
        let mut lod = CharacterTakeLod::new(PoseLodSettings::default()).unwrap();
        assert!(
            lod.update(&mut player, 0.25, 100., &take, &skeleton, &[0.])
                .unwrap()
                .2
        );
        let (pose, events, sampled) = lod
            .update(&mut player, 0.25, 100., &take, &skeleton, &[0.])
            .unwrap();
        assert!(!sampled);
        assert_eq!(events[0].name, "step");
        assert_eq!(pose.morph_weights, [0.125]);
        assert!(
            lod.update(&mut player, 0., 1., &take, &skeleton, &[0.])
                .unwrap()
                .2
        );
        assert!(lod
            .update(&mut player, 0.1, f32::NAN, &take, &skeleton, &[0.])
            .is_err());
        assert_eq!(player.time(), 0.5);
        lod.reset();
        assert!(
            lod.update(&mut player, 0., 100., &take, &skeleton, &[0.])
                .unwrap()
                .2
        );
    }
}
