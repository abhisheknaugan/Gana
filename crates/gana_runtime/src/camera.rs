use crate::{CollisionWorld, TerrainCollision};
use gana_core::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    FirstPerson,
    ThirdPerson,
    Scene,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraRig {
    pub mode: CameraMode,
    pub eye_height: f32,
    pub follow_distance: f32,
    pub collision_padding: f32,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            mode: CameraMode::FirstPerson,
            eye_height: 1.6,
            follow_distance: 4.,
            collision_padding: 0.2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    pub position: [f32; 3],
    pub forward: [f32; 3],
}

impl CameraPose {
    /// Convert an authored world-space camera to a renderable pose.
    pub fn from_scene_camera(camera: gana_core::SceneCamera) -> Result<Self, String> {
        camera.validate()?;
        let (sy, cy) = camera.yaw.sin_cos();
        let (sp, cp) = camera.pitch.sin_cos();
        Ok(Self {
            position: camera.position,
            forward: [sy * cp, sp, cy * cp],
        })
    }
}

impl CameraRig {
    /// Follow a feet position using terrain obstruction.
    pub fn pose(
        &self,
        scene: &Scene,
        feet: [f32; 3],
        yaw: f32,
        pitch: f32,
    ) -> Result<CameraPose, String> {
        self.pose_internal(scene, None, [None, None], feet, yaw, pitch)
    }

    pub(crate) fn pose_cached(
        &self,
        scene: &Scene,
        terrain: &TerrainCollision,
        colliders: [Option<&CollisionWorld>; 2],
        feet: [f32; 3],
        yaw: f32,
        pitch: f32,
    ) -> Result<CameraPose, String> {
        self.pose_internal(scene, Some(terrain), colliders, feet, yaw, pitch)
    }

    fn pose_internal(
        &self,
        scene: &Scene,
        terrain: Option<&TerrainCollision>,
        colliders: [Option<&CollisionWorld>; 2],
        feet: [f32; 3],
        yaw: f32,
        pitch: f32,
    ) -> Result<CameraPose, String> {
        if !feet.iter().chain([&yaw, &pitch]).all(|v| v.is_finite())
            || !(0. ..=10.).contains(&self.eye_height)
            || !(0.1..=100.).contains(&self.follow_distance)
            || !(0. ..=10.).contains(&self.collision_padding)
        {
            return Err("Invalid camera rig".into());
        }
        if self.mode == CameraMode::Scene {
            return scene
                .scene_camera
                .ok_or("No scene camera is set".to_string())
                .and_then(CameraPose::from_scene_camera);
        }
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let forward = [sy * cp, sp, cy * cp];
        let eye = [feet[0], feet[1] + self.eye_height, feet[2]];
        let mut position = eye;
        if self.mode == CameraMode::ThirdPerson {
            let back = forward.map(|v| -v);
            let terrain_distance = match terrain {
                Some(cache) if self.collision_padding >= 0.001 => cache
                    .cast_sphere(
                        eye,
                        self.collision_padding,
                        back,
                        self.follow_distance,
                        None,
                    )?
                    .map(|hit| hit.distance),
                Some(cache) => cache.ray_distance(eye, back, self.follow_distance),
                None => scene
                    .terrain_raycast(eye, back, self.follow_distance, None)?
                    .map(|h| (h.distance - self.collision_padding).max(0.)),
            };
            let mut distance = terrain_distance.unwrap_or(self.follow_distance);
            for world in colliders.into_iter().flatten() {
                if self.collision_padding >= 0.001 {
                    if world.overlaps_sphere(eye, self.collision_padding, false, None)? {
                        distance = 0.;
                        continue;
                    }
                    if let Some(h) = world.cast_sphere(
                        eye,
                        self.collision_padding,
                        back,
                        distance,
                        false,
                        None,
                    )? {
                        distance = distance.min(h.distance);
                    }
                } else if let Some(h) = world.raycast(eye, back, distance, false, None)? {
                    distance = distance.min(h.distance);
                }
            }
            position = std::array::from_fn(|i| eye[i] + back[i] * distance);
        }
        Ok(CameraPose { position, forward })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{HeightField, MeshAsset, SceneObject, TerrainAsset, Transform};

    #[test]
    fn scene_camera_mode_uses_authored_pose() {
        let camera = gana_core::SceneCamera {
            position: [2., 3., 4.],
            yaw: 0.5,
            pitch: -0.2,
        };
        let scene = Scene {
            scene_camera: Some(camera),
            ..Default::default()
        };
        let rig = CameraRig {
            mode: CameraMode::Scene,
            ..Default::default()
        };
        let pose = rig.pose(&scene, [100.; 3], 1., 0.).unwrap();
        assert_eq!(pose, CameraPose::from_scene_camera(camera).unwrap());
        assert!(rig.pose(&Scene::default(), [0.; 3], 0., 0.).is_err());
        assert!(CameraPose::from_scene_camera(gana_core::SceneCamera {
            pitch: f32::NAN,
            ..camera
        })
        .is_err());
        let play = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        assert_eq!(play.camera_pose(&rig, 0., 0.).unwrap(), pose);
    }

    #[test]
    fn camera_rig_shortens_follow_distance_at_terrain() {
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
        let rig = CameraRig {
            mode: CameraMode::ThirdPerson,
            ..Default::default()
        };
        let pose = rig.pose(&scene, [0.; 3], 0., 1.).unwrap();
        assert!(pose.position[1] > 0.);
        assert!(pose.position[2].abs() < 4.);
        let first = CameraRig::default().pose(&scene, [0.; 3], 0., 1.).unwrap();
        assert_eq!(first.position, [0., 1.6, 0.]);
        assert!(rig.pose(&scene, [f32::NAN; 3], 0., 0.).is_err());
    }

    #[test]
    fn follow_camera_avoids_static_boxes_and_ignores_triggers() {
        use crate::BoxCollider;
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [0., 1.6, -2.],
                ..Default::default()
            },
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rig = CameraRig {
            mode: CameraMode::ThirdPerson,
            ..Default::default()
        };
        let mut world = CollisionWorld::default();
        let mut wall = BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        };
        world.sync(&scene, &[wall]).unwrap();
        let pose = rig
            .pose_cached(&scene, &terrain, [Some(&world), None], [0.; 3], 0., 0.)
            .unwrap();
        assert!((pose.position[2] + 1.3).abs() < 0.001);
        wall.trigger = true;
        world.sync(&scene, &[wall]).unwrap();
        let pose = rig
            .pose_cached(&scene, &terrain, [Some(&world), None], [0.; 3], 0., 0.)
            .unwrap();
        assert!((pose.position[2] + 4.).abs() < 0.001);
    }

    #[test]
    fn follow_camera_sweeps_around_box_edges() {
        use crate::BoxCollider;
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall edge".into(),
            transform: Transform {
                position: [0.65, 1.6, -2.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rig = CameraRig {
            mode: CameraMode::ThirdPerson,
            ..Default::default()
        };
        let pose = rig
            .pose_cached(&scene, &terrain, [Some(&world), None], [0.; 3], 0., 0.)
            .unwrap();
        let expected = -1.5 + (0.2_f32.powi(2) - 0.15_f32.powi(2)).sqrt();
        assert!((pose.position[2] - expected).abs() < 0.001);
        let thin = CameraRig {
            collision_padding: 0.,
            ..rig
        };
        let pose = thin
            .pose_cached(&scene, &terrain, [Some(&world), None], [0.; 3], 0., 0.)
            .unwrap();
        assert_eq!(pose.position[2], -4.);
        let near = rig
            .pose_cached(
                &scene,
                &terrain,
                [Some(&world), None],
                [0.5, 0., -1.4],
                0.,
                0.,
            )
            .unwrap();
        assert!((near.position[2] + 1.4).abs() < 0.001);
    }
}
