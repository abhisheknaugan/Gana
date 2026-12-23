use crate::{AnimationMachine, Character, CollisionWorld};
use gana_core::{AnimationEvent, JointPose, Rotation, Scene, Skeleton};

/// Couples a state machine to a terrain character. The caller drives parameters through `animation_mut`.
pub struct AnimatedCharacter {
    animation: AnimationMachine,
    skeleton: Skeleton,
    root: usize,
    pub character: Character,
    pub facing: Rotation,
}

pub struct AnimatedCharacterFrame {
    pub pose: Vec<JointPose>,
    pub events: Vec<AnimationEvent>,
}

impl AnimatedCharacter {
    pub fn new(
        animation: AnimationMachine,
        skeleton: Skeleton,
        root: usize,
        character: Character,
        facing: Rotation,
    ) -> Result<Self, String> {
        animation.sample_in_place(&skeleton, root)?;
        Ok(Self {
            animation,
            skeleton,
            root,
            character,
            facing,
        })
    }

    pub fn animation_mut(&mut self) -> &mut AnimationMachine {
        &mut self.animation
    }

    /// Advance animation, move through collisions and apply root rotation as one step.
    /// Gravity controls vertical position. Failed steps preserve playback and character state.
    pub fn step(
        &mut self,
        scene: &Scene,
        colliders: Option<&CollisionWorld>,
        jump_pressed: bool,
        dt: f32,
    ) -> Result<AnimatedCharacterFrame, String> {
        let checkpoint = self.animation.checkpoint();
        let mut character = self.character.clone();
        let result = (|| {
            let (motion, events) = self.animation.advance_with_root_motion(
                f64::from(dt),
                &self.skeleton,
                self.root,
            )?;
            let pose = self.animation.sample_in_place(&self.skeleton, self.root)?;
            character.step_with_root_motion(
                scene,
                colliders,
                motion,
                self.facing,
                jump_pressed,
                dt,
            )?;
            Ok((
                AnimatedCharacterFrame { pose, events },
                self.facing.compose(motion.rotation),
            ))
        })();
        match result {
            Ok((frame, facing)) => {
                self.character = character;
                self.facing = facing;
                Ok(frame)
            }
            Err(error) => {
                self.animation.restore(checkpoint);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnimationState, PlaybackMode};
    use gana_core::{AnimationClip, AnimationTrack, Interpolation, Joint, Keyframe, TrackProperty};

    fn make_actor() -> AnimatedCharacter {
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
        let turn = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0., 0., 0., 1.]),
                Keyframe::new(1., [0., 0.70710677, 0., 0.70710677]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track, turn])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.05,
                name: "step".into(),
            }])
            .unwrap();
        let machine = AnimationMachine::new(
            vec![clip],
            vec![AnimationState {
                name: "turn".into(),
                clip: 0,
                speed: 1.,
                mode: PlaybackMode::Loop,
            }],
            vec![],
            0,
        )
        .unwrap();
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        AnimatedCharacter::new(
            machine,
            skeleton,
            0,
            Character::new([0.; 3]).unwrap(),
            Rotation::default(),
        )
        .unwrap()
    }

    #[test]
    fn animated_step_rolls_back_after_character_rejects_delta() {
        let scene = Scene::default();
        let mut actor = make_actor();
        let mut reference = make_actor();
        assert!(actor.step(&scene, None, false, 0.2).is_err());
        assert_eq!(actor.character.position, [0.; 3]);
        assert_eq!(actor.facing, Rotation::default());
        let frame = actor.step(&scene, None, false, 0.1).unwrap();
        let expected = reference.step(&scene, None, false, 0.1).unwrap();
        assert_eq!(frame.pose, expected.pose);
        assert_eq!(frame.events, expected.events);
        assert_eq!(frame.events[0].name, "step");
        assert_eq!(actor.character, reference.character);
        assert_eq!(actor.facing, reference.facing);
        assert_ne!(actor.facing, Rotation::default());
        assert_eq!(frame.pose[0].translation, [0.; 3]);
    }
}
