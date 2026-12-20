use crate::InputFrame;
use gana_core::{Scene, TerrainHit};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterConfig {
    pub speed: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub step_height: f32,
    pub ground_snap: f32,
    pub max_slope_degrees: f32,
}

impl Default for CharacterConfig {
    fn default() -> Self {
        Self {
            speed: 5.,
            gravity: 20.,
            jump_speed: 6.,
            step_height: 0.35,
            ground_snap: 0.1,
            max_slope_degrees: 45.,
        }
    }
}

/// A feet-positioned terrain controller. Mesh and rigid-body collisions are not yet supported.
#[derive(Clone, Debug, PartialEq)]
pub struct Character {
    pub position: [f32; 3],
    pub vertical_velocity: f32,
    pub grounded: bool,
    pub config: CharacterConfig,
}

fn ground(scene: &Scene, x: f32, z: f32) -> Result<Option<TerrainHit>, String> {
    let transforms = scene.world_transforms()?;
    let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
    for (object, world) in scene.objects.iter().zip(transforms) {
        let Some(id) = object.mesh.filter(|id| scene.terrain(*id).is_some()) else {
            continue;
        };
        let bounds = scene.asset(id).ok_or("Missing terrain mesh")?.mesh.bounds();
        for corner in 0..8 {
            let y = world.point(std::array::from_fn(|a| bounds[(corner >> a) & 1][a]))[1];
            top = top.max(y);
            bottom = bottom.min(y);
        }
    }
    if !top.is_finite() || !bottom.is_finite() {
        return Ok(None);
    }
    scene.terrain_raycast([x, top + 1., z], [0., -1., 0.], top - bottom + 2., None)
}

impl Character {
    pub fn new(position: [f32; 3]) -> Result<Self, String> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err("Invalid character position".into());
        }
        Ok(Self {
            position,
            vertical_velocity: 0.,
            grounded: false,
            config: CharacterConfig::default(),
        })
    }

    pub fn step(&mut self, scene: &Scene, input: InputFrame, dt: f32) -> Result<(), String> {
        let c = self.config;
        if !(0.00001..=0.1).contains(&dt)
            || !self
                .position
                .iter()
                .chain(&input.movement)
                .all(|v| v.is_finite())
            || !self.vertical_velocity.is_finite()
            || !(0. ..=1000.).contains(&c.speed)
            || !(0. ..=1000.).contains(&c.gravity)
            || !(0. ..=1000.).contains(&c.jump_speed)
            || !(0. ..=100.).contains(&c.step_height)
            || !(0. ..=100.).contains(&c.ground_snap)
            || !(0. ..=89.).contains(&c.max_slope_degrees)
        {
            return Err("Invalid character state or step".into());
        }
        let [x, y, z] = self.position;
        let length = input.movement[0].hypot(input.movement[1]).max(1.);
        let (mut nx, mut nz) = (
            x + input.movement[0] / length * c.speed * dt,
            z + input.movement[1] / length * c.speed * dt,
        );
        let slope_limit = c.max_slope_degrees.to_radians().cos();
        let mut hit = ground(scene, nx, nz)?;
        if self.grounded
            && hit.is_some_and(|h| h.position[1] > y + c.step_height || h.normal[1] < slope_limit)
        {
            nx = x;
            nz = z;
            hit = ground(scene, nx, nz)?;
        }
        let jumping = self.grounded && input.jump_pressed;
        let velocity = if jumping {
            c.jump_speed
        } else {
            self.vertical_velocity - c.gravity * dt
        };
        let mut ny = y + velocity * dt;
        let mut grounded = false;
        let mut velocity = velocity;
        if let Some(h) = hit.filter(|h| h.normal[1] >= slope_limit) {
            let floor = h.position[1];
            let snap = if self.grounded && !jumping {
                c.ground_snap
            } else {
                0.
            };
            if !jumping && ny <= floor + snap && y >= floor - c.step_height {
                ny = floor;
                velocity = 0.;
                grounded = true;
            }
        }
        if ![nx, ny, nz, velocity].iter().all(|v| v.is_finite()) {
            return Err("Character position overflow".into());
        }
        self.position = [nx, ny, nz];
        self.vertical_velocity = velocity;
        self.grounded = grounded;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset, Transform};

    fn terrain() -> Scene {
        let field = HeightField::flat(33, 33, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform::default(),
        });
        scene
    }

    #[test]
    fn character_walks_jumps_and_lands_on_terrain() {
        let scene = terrain();
        let mut c = Character::new([0., 1., 0.]).unwrap();
        for _ in 0..60 {
            c.step(&scene, InputFrame::default(), 1. / 60.).unwrap();
        }
        assert!(c.grounded);
        assert_eq!(c.position[1], 0.);
        c.step(
            &scene,
            InputFrame {
                movement: [1., 0.],
                jump_pressed: true,
            },
            1. / 60.,
        )
        .unwrap();
        assert!(!c.grounded && c.position[1] > 0.);
        for _ in 0..60 {
            c.step(
                &scene,
                InputFrame {
                    movement: [1., 0.],
                    jump_pressed: false,
                },
                1. / 60.,
            )
            .unwrap();
        }
        assert!(c.grounded && c.position[0] > 5.);
        assert_eq!(c.position[1], 0.);
        let before = c.clone();
        assert!(c.step(&scene, InputFrame::default(), f32::NAN).is_err());
        assert_eq!(c, before);
    }
}
