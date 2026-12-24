use crate::{
    AnimationMachine, BipedFootPlants, Character, CollisionWorld, FootLockRig, FootPlantStatus,
    IkResult, TerrainCollision, TerrainFootProbe, TerrainPosePlantFrame,
};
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

/// Foot rig and terrain probe settings in left/right order.
#[derive(Clone, Copy, Debug)]
pub struct CharacterFootPlantConfig {
    pub rigs: [FootLockRig; 2],
    pub probes: [TerrainFootProbe; 2],
    /// Transform from skeleton space into the character's facing space.
    pub skeleton_to_character: JointPose,
}

pub struct PlantedCharacterFrame {
    pub animation: AnimatedCharacterFrame,
    pub feet: [Option<IkResult>; 2],
    pub plants: [FootPlantStatus; 2],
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

    /// Advance movement and apply terrain foot plants to the resulting in-place pose.
    /// Failed queries or IK restore playback, movement and facing.
    #[allow(clippy::too_many_arguments)]
    pub fn step_with_foot_plants(
        &mut self,
        scene: &Scene,
        colliders: Option<&CollisionWorld>,
        jump_pressed: bool,
        dt: f32,
        terrain: &TerrainCollision,
        plants: &mut BipedFootPlants,
        config: CharacterFootPlantConfig,
    ) -> Result<PlantedCharacterFrame, String> {
        config.skeleton_to_character.validate()?;
        if config
            .skeleton_to_character
            .scale
            .iter()
            .any(|v| (*v - 1.).abs() > 1e-5)
        {
            return Err("Foot plants require a unit-scale skeleton transform".into());
        }
        let checkpoint = self.animation.checkpoint();
        let character = self.character.clone();
        let facing = self.facing;
        let result = (|| {
            let mut animation = self.step(scene, colliders, jump_pressed, dt)?;
            let offset = self
                .facing
                .rotate_vector(config.skeleton_to_character.translation);
            let world = JointPose {
                translation: std::array::from_fn(|i| self.character.position[i] + offset[i]),
                rotation: self.facing.compose(config.skeleton_to_character.rotation),
                ..Default::default()
            };
            let frames = std::array::from_fn(|i| TerrainPosePlantFrame {
                dt,
                skeleton_world: world,
                rig: config.rigs[i],
                probe: config.probes[i],
            });
            let feet = plants.update_from_pose_on_terrain(
                &self.skeleton,
                &mut animation.pose,
                terrain,
                frames,
            )?;
            Ok(PlantedCharacterFrame {
                animation,
                feet,
                plants: plants.status(),
            })
        })();
        if result.is_err() {
            self.animation.restore(checkpoint);
            self.character = character;
            self.facing = facing;
        }
        result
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
        self.advance(dt, |character, motion, facing| {
            character.step_with_root_motion(scene, colliders, motion, facing, jump_pressed, dt)
        })
    }

    /// Advance root motion through the play session's terrain, meshes and box colliders.
    pub fn step_in_session(
        &mut self,
        session: &crate::PlaySession,
        jump_pressed: bool,
        dt: f32,
    ) -> Result<AnimatedCharacterFrame, String> {
        self.advance(dt, |character, motion, facing| {
            session.step_character_root_motion(character, motion, facing, jump_pressed, dt)
        })
    }

    fn advance(
        &mut self,
        dt: f32,
        move_character: impl FnOnce(&mut Character, crate::RootMotion, Rotation) -> Result<(), String>,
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
            move_character(&mut character, motion, self.facing)?;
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

    #[test]
    fn animated_character_runs_paired_terrain_plants() {
        use crate::{FootLockSettings, FootPlantSettings};
        use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset};
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ground".into(),
            transform: Default::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut joints = vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }];
        for (side, x) in [("left", -0.2), ("right", 0.2)] {
            let hip = joints.len();
            for (name, parent, translation) in [
                ("hip", 0, [x, 0.9, 0.]),
                ("knee", hip, [0., -0.45, 0.1]),
                ("foot", hip + 1, [0., -0.45, -0.1]),
            ] {
                joints.push(Joint {
                    name: format!("{side}_{name}"),
                    parent: Some(parent),
                    rest: JointPose {
                        translation,
                        ..Default::default()
                    },
                });
            }
        }
        let skeleton = Skeleton::new(joints).unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![Keyframe::new(0., [0.; 4]), Keyframe::new(1., [0.; 4])],
        )
        .unwrap();
        let clip = AnimationClip::new("idle".into(), 7, vec![track]).unwrap();
        let machine = AnimationMachine::new(
            vec![clip],
            vec![AnimationState {
                name: "idle".into(),
                clip: 0,
                speed: 1.,
                mode: PlaybackMode::Loop,
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut actor = AnimatedCharacter::new(
            machine,
            skeleton,
            0,
            Character::new([0.; 3]).unwrap(),
            Rotation::default(),
        )
        .unwrap();
        let plant = FootPlantSettings {
            enter_speed: 1.,
            exit_speed: 2.,
            enter_height: 0.1,
            exit_height: 0.2,
            enter_seconds: 0.,
        };
        let lock = FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.,
        };
        let mut plants = BipedFootPlants::new([plant; 2], [lock; 2]).unwrap();
        let rig = FootLockRig {
            chain: [1, 2, 3],
            sole_up: [0., 1., 0.],
            sole_height: 0.,
            pole: [0., 0., 1.],
        };
        let probe = TerrainFootProbe {
            up: 0.2,
            down: 0.3,
            sole_up: rig.sole_up,
            sole_height: 0.,
            pole: rig.pole,
            weight: 1.,
            max_slope_degrees: 45.,
            exclude: None,
        };
        let config = CharacterFootPlantConfig {
            rigs: [
                rig,
                FootLockRig {
                    chain: [4, 5, 6],
                    ..rig
                },
            ],
            probes: [probe; 2],
            skeleton_to_character: JointPose::default(),
        };
        let first = actor
            .step_with_foot_plants(&scene, None, false, 0.05, &terrain, &mut plants, config)
            .unwrap();
        assert!(first.feet.iter().all(Option::is_none));
        assert!(first
            .plants
            .iter()
            .all(|plant| !plant.planted && plant.lock.is_none()));
        let second = actor
            .step_with_foot_plants(&scene, None, false, 0.05, &terrain, &mut plants, config)
            .unwrap();
        assert!(second.feet.iter().all(Option::is_some));
        assert!(second
            .plants
            .iter()
            .all(|plant| plant.planted && plant.lock.is_some()));
        assert!(second
            .feet
            .iter()
            .flatten()
            .all(|foot| foot.target_error < 1e-4));
    }

    #[test]
    fn failed_foot_plant_step_restores_animation_and_character() {
        use crate::{FootLockSettings, FootPlantSettings};
        let scene = Scene::default();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut actor = make_actor();
        let mut reference = make_actor();
        let plant = FootPlantSettings {
            enter_speed: 1.,
            exit_speed: 2.,
            enter_height: 0.1,
            exit_height: 0.2,
            enter_seconds: 0.,
        };
        let lock = FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.,
        };
        let mut plants = BipedFootPlants::new([plant; 2], [lock; 2]).unwrap();
        let rig = FootLockRig {
            chain: [0, 0, 0],
            sole_up: [0., 1., 0.],
            sole_height: 0.,
            pole: [0., 1., 0.],
        };
        let probe = TerrainFootProbe {
            up: 0.1,
            down: 0.2,
            sole_up: rig.sole_up,
            sole_height: 0.,
            pole: rig.pole,
            weight: 1.,
            max_slope_degrees: 45.,
            exclude: None,
        };
        let config = CharacterFootPlantConfig {
            rigs: [rig; 2],
            probes: [probe; 2],
            skeleton_to_character: JointPose::default(),
        };
        assert!(actor
            .step_with_foot_plants(&scene, None, false, 0.1, &terrain, &mut plants, config)
            .is_err());
        assert_eq!(actor.character, reference.character);
        assert_eq!(actor.facing, reference.facing);
        let actual = actor.step(&scene, None, false, 0.1).unwrap();
        let expected = reference.step(&scene, None, false, 0.1).unwrap();
        assert_eq!(actual.pose, expected.pose);
        assert_eq!(actual.events, expected.events);
    }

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
    fn session_root_motion_respects_mesh_and_rolls_back_invalid_steps() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        let mut scene = Scene::default();
        let wall = Mesh::new(
            vec![[1., -5., -5.], [1., 5., -5.], [1., -5., 5.], [1., 5., 5.]],
            vec![[0, 1, 2], [2, 1, 3]],
        )
        .unwrap();
        let mesh = scene
            .add_asset(MeshAsset::new("Wall".into(), wall).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Wall".into(),
            transform: Transform::default(),
        });
        let mut session = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        session.set_mesh_colliders(&[1]).unwrap();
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
        let clip = AnimationClip::new("walk".into(), 1, vec![track]).unwrap();
        let machine = AnimationMachine::new(
            vec![clip],
            vec![AnimationState {
                name: "walk".into(),
                clip: 0,
                speed: 1.,
                mode: PlaybackMode::Once,
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut actor = AnimatedCharacter::new(
            machine,
            skeleton,
            0,
            Character::new([0.; 3]).unwrap(),
            Rotation::default(),
        )
        .unwrap();
        actor.character.config.gravity = 0.;
        assert!(actor.step_in_session(&session, false, 0.2).is_err());
        for _ in 0..20 {
            actor.step_in_session(&session, false, 0.05).unwrap();
        }
        assert!(
            (actor.character.position[0] - 0.749).abs() < 0.005,
            "{:?}",
            actor.character
        );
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
