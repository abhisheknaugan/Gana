use crate::{BoxCollider, Character, CollisionWorld, FixedClock, InputMap, StepPlan};
use gana_core::Scene;

/// A play session owns a scene snapshot and never changes the editor scene.
pub struct PlaySession {
    scene: Scene,
    clock: FixedClock,
    input: InputMap,
    character: Character,
    previous: [f32; 3],
    paused: bool,
    alpha: f32,
    view_yaw: Option<f32>,
    colliders: Option<CollisionWorld>,
}

impl PlaySession {
    pub fn new(scene: &Scene, spawn: [f32; 3]) -> Result<Self, String> {
        scene.world_transforms()?;
        Ok(Self {
            scene: scene.clone(),
            clock: FixedClock::new(60., 8)?,
            input: InputMap::default(),
            character: Character::new(spawn)?,
            previous: spawn,
            paused: false,
            alpha: 1.,
            view_yaw: None,
            colliders: None,
        })
    }

    pub fn new_with_colliders(
        scene: &Scene,
        spawn: [f32; 3],
        boxes: &[BoxCollider],
    ) -> Result<Self, String> {
        let mut session = Self::new(scene, spawn)?;
        let mut world = CollisionWorld::default();
        world.sync(scene, boxes)?;
        session.colliders = Some(world);
        Ok(session)
    }

    fn step_character(
        &self,
        character: &mut Character,
        input: crate::InputFrame,
        dt: f32,
    ) -> Result<(), String> {
        match &self.colliders {
            Some(world) => character.step_with_colliders(&self.scene, world, input, dt),
            None => character.step(&self.scene, input, dt),
        }
    }

    pub fn input(&mut self) -> &mut InputMap {
        &mut self.input
    }
    pub fn character(&self) -> &Character {
        &self.character
    }
    pub fn camera_pose(
        &self,
        rig: &crate::CameraRig,
        yaw: f32,
        pitch: f32,
    ) -> Result<crate::CameraPose, String> {
        rig.pose(&self.scene, self.render_position(), yaw, pitch)
    }
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Rotate action movement into the camera's horizontal basis.
    pub fn set_view_yaw(&mut self, yaw: f32) -> Result<(), String> {
        if !yaw.is_finite() {
            return Err("Invalid view yaw".into());
        }
        self.view_yaw = Some(yaw);
        Ok(())
    }

    fn input_frame(input: &mut InputMap, yaw: Option<f32>) -> crate::InputFrame {
        let mut frame = input.tick();
        if let Some(yaw) = yaw {
            let (s, c) = yaw.sin_cos();
            let [x, z] = frame.movement;
            frame.movement = [-c * x - s * z, s * x - c * z];
        }
        frame
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            self.clock.reset();
            self.input.clear();
            self.previous = self.character.position;
            self.alpha = 1.;
        }
    }

    pub fn render_position(&self) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.previous[i] + (self.character.position[i] - self.previous[i]) * self.alpha
        })
    }

    pub fn advance(&mut self, elapsed: f64) -> Result<StepPlan, String> {
        if self.paused {
            return Ok(StepPlan {
                steps: 0,
                step_seconds: 1. / 60.,
                alpha: 1.,
                dropped_seconds: 0.,
            });
        }
        let mut clock = self.clock.clone();
        let plan = clock.advance(elapsed)?;
        let mut character = self.character.clone();
        let mut input = self.input.clone();
        let mut previous = self.previous;
        for _ in 0..plan.steps {
            previous = character.position;
            self.step_character(
                &mut character,
                Self::input_frame(&mut input, self.view_yaw),
                plan.step_seconds as f32,
            )?;
        }
        self.clock = clock;
        self.character = character;
        self.input = input;
        self.previous = previous;
        self.alpha = plan.alpha as f32;
        Ok(plan)
    }

    pub fn step_once(&mut self) -> Result<(), String> {
        if !self.paused {
            return Err("Pause the session before stepping".into());
        }
        let mut character = self.character.clone();
        let mut input = self.input.clone();
        self.step_character(
            &mut character,
            Self::input_frame(&mut input, self.view_yaw),
            1. / 60.,
        )?;
        self.previous = self.character.position;
        self.character = character;
        self.input = input;
        self.alpha = 1.;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;

    #[test]
    fn session_pauses_steps_and_isolates_scene() {
        let mut scene = Scene::default();
        let mut play = PlaySession::new(&scene, [0., 1., 0.]).unwrap();
        scene.objects.clear();
        play.input().bind(1, Action::Right);
        play.input().set_key(1, true);
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.);
        play.set_paused(true);
        let before = play.character().position;
        assert_eq!(play.advance(1.).unwrap().steps, 0);
        assert_eq!(play.character().position, before);
        play.input().set_key(1, true);
        play.step_once().unwrap();
        assert!(play.character().position[0] > before[0]);
        play.set_paused(false);
        assert!(play.step_once().is_err());
    }

    #[test]
    fn view_relative_input_follows_camera_heading() {
        let mut play = PlaySession::new(&Scene::default(), [0.; 3]).unwrap();
        play.input().bind(1, Action::Forward);
        play.input().set_key(1, true);
        play.set_view_yaw(std::f32::consts::FRAC_PI_2).unwrap();
        play.advance(1. / 60.).unwrap();
        assert!(play.character().position[0] > 0.08);
        assert!(play.character().position[2].abs() < 0.001);
        assert!(play.set_view_yaw(f32::NAN).is_err());
    }

    #[test]
    fn play_session_uses_supplied_box_colliders() {
        use gana_core::{SceneObject, Transform};
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [2., 1., 0.],
                ..Default::default()
            },
        });
        let mut play = PlaySession::new_with_colliders(
            &scene,
            [0., 0., 0.],
            &[BoxCollider {
                object: 1,
                half_extents: [0.5, 2., 2.],
                trigger: false,
            }],
        )
        .unwrap();
        play.input().bind(1, Action::Right);
        play.input().set_key(1, true);
        for _ in 0..30 {
            play.advance(1. / 60.).unwrap();
        }
        assert!(play.character().position[0] <= 1.251);
    }
}
