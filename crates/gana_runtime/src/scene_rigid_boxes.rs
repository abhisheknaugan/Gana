//! Opt-in adapter for testing the discrete rigid-box world with scene colliders.

use crate::{RigidBox, RigidBoxMaterial, RigidBoxWorld};
use gana_core::{Affine, JointPose, Scene, Transform};
use std::collections::{BTreeMap, HashMap};

/// A snapshot of scene box colliders. Changes never modify the authoring scene.
/// Terrain, mesh collisions, triggers and buoyancy are not simulated here.
#[derive(Clone, Debug)]
pub struct SceneRigidBoxes {
    world: RigidBoxWorld,
    dynamic_scales: BTreeMap<u64, [f32; 3]>,
}

impl SceneRigidBoxes {
    /// Import box colliders only. Reject unsupported triggers and buoyancy
    /// rather than silently treating them as ordinary solid boxes.
    pub fn from_scene_boxes(scene: &Scene) -> Result<Self, String> {
        scene.validate_box_colliders()?;
        let transforms = scene.world_transforms()?;
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        let mut world = RigidBoxWorld::default();
        let mut dynamic_scales = BTreeMap::new();
        for collider in &scene.box_colliders {
            if collider.trigger || collider.body.is_some_and(|body| body.buoyancy.is_some()) {
                return Err("Rigid box adapter does not support triggers or buoyancy".into());
            }
            let index = *objects.get(&collider.object).ok_or("Missing box object")?;
            let transform = JointPose::from_affine(transforms[index])?;
            let rotation = transform.rotation;
            let extents =
                std::array::from_fn(|i| collider.half_extents[i] * transform.scale[i].abs());
            let (mass, material) =
                collider
                    .body
                    .map_or((1., RigidBoxMaterial::default()), |body| {
                        (
                            body.mass,
                            RigidBoxMaterial {
                                restitution: body.restitution,
                                friction: body.friction,
                            },
                        )
                    });
            let body = RigidBox::new(transform.translation, extents, mass, rotation)?;
            world.insert(collider.object, body, collider.body.is_none(), material)?;
            if collider.body.is_some() {
                dynamic_scales.insert(collider.object, scene.objects[index].transform.scale);
            }
        }
        Ok(Self {
            world,
            dynamic_scales,
        })
    }

    pub fn world(&self) -> &RigidBoxWorld {
        &self.world
    }

    pub fn step(&mut self, dt: f32) -> Result<(), String> {
        self.world.step(dt)
    }

    pub fn apply_impulse_at(
        &mut self,
        id: u64,
        point: [f32; 3],
        impulse: [f32; 3],
    ) -> Result<(), String> {
        self.world.apply_impulse_at(id, point, impulse)
    }

    /// Return a dynamic root's simulated transform with its authored scale.
    /// This is a preview pose and is not written back into the scene.
    pub fn pose(&self, id: u64) -> Result<Option<Transform>, String> {
        let Some(&scale) = self.dynamic_scales.get(&id) else {
            return Ok(None);
        };
        let body = self.world.body(id).ok_or("Missing rigid world body")?;
        let rotation = body.rotation();
        let affine = Affine {
            basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
                .map(|axis| rotation.rotate_vector(axis)),
            translation: body.position(),
        };
        let mut pose = affine.to_transform()?;
        pose.scale = scale;
        Ok(Some(pose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{BoxBody, BoxCollider, Buoyancy, SceneObject};

    fn object(id: u64, parent: Option<u64>, transform: Transform) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: id.to_string(),
            transform,
        }
    }

    fn scene() -> Scene {
        let mut scene = Scene::default();
        scene.objects.push(object(
            1,
            None,
            Transform {
                position: [0., 2., 0.],
                scale: [2., 1., 1.],
                ..Transform::default()
            },
        ));
        scene.objects.push(object(
            2,
            None,
            Transform {
                position: [0., -0.5, 0.],
                ..Transform::default()
            },
        ));
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody::default()),
        });
        scene.box_colliders.push(BoxCollider {
            object: 2,
            half_extents: [5., 0.5, 5.],
            trigger: false,
            body: None,
        });
        scene
    }

    #[test]
    fn scene_boxes_preview_preserves_authoring_and_scale() {
        let scene = scene();
        let original = scene.clone();
        let mut preview = SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
        let initial = preview.pose(1).unwrap().unwrap();
        assert_eq!(initial.scale, [2., 1., 1.]);
        assert_eq!(initial.position, [0., 2., 0.]);
        assert!(preview.pose(2).unwrap().is_none());
        preview
            .apply_impulse_at(1, [0., 2.5, 0.], [1., 0., 0.])
            .unwrap();
        preview.step(1. / 60.).unwrap();
        let pose = preview.pose(1).unwrap().unwrap();
        assert!(pose.position[0] > 0.);
        assert!(pose.rotation[2].abs() > 0.);
        assert_eq!(pose.scale, initial.scale);
        assert_eq!(scene, original);
        assert!(preview.apply_impulse_at(2, [0.; 3], [1.; 3]).is_err());
    }

    #[test]
    fn scene_adapter_rejects_unsupported_trigger_buoyancy_and_shear() {
        let mut s = scene();
        s.box_colliders[1].trigger = true;
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
        s.box_colliders[1].trigger = false;
        s.box_colliders[0].body.as_mut().unwrap().buoyancy = Some(Buoyancy::default());
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
        let mut s = scene();
        s.objects.push(object(
            3,
            None,
            Transform {
                scale: [2., 1., 1.],
                ..Transform::default()
            },
        ));
        s.objects[1].parent = Some(3);
        s.objects[1].transform.rotation[1] = 45.;
        assert!(SceneRigidBoxes::from_scene_boxes(&s).is_err());
    }

    #[test]
    fn static_hierarchical_boxes_use_world_space_bounds() {
        let mut s = scene();
        s.objects.push(object(
            3,
            None,
            Transform {
                position: [5., 0., 0.],
                rotation: [0., 90., 0.],
                ..Transform::default()
            },
        ));
        s.objects[1].parent = Some(3);
        let preview = SceneRigidBoxes::from_scene_boxes(&s).unwrap();
        let p = preview.world().body(2).unwrap().position();
        assert!((p[0] - 5.).abs() < 1e-5);
        assert!((p[1] + 0.5).abs() < 1e-5);
    }
}
