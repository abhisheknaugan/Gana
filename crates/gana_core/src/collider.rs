use crate::Scene;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCollider {
    pub object: u64,
    /// Half sizes in object-local coordinates, centered on the object origin.
    pub half_extents: [f32; 3],
    pub trigger: bool,
    pub body: Option<BoxBody>,
}

/// Translational dynamics settings for a root box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxBody {
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
}

impl Default for BoxBody {
    fn default() -> Self {
        Self {
            mass: 1.,
            restitution: 0.,
            friction: 0.5,
        }
    }
}

impl BoxCollider {
    pub fn validate(&self) -> Result<(), String> {
        if self.object == 0
            || self
                .half_extents
                .iter()
                .any(|v| !(0.001..=1000.).contains(v))
            || self.body.is_some_and(|b| {
                self.trigger
                    || !(0.001..=1e6).contains(&b.mass)
                    || !(0. ..=1.).contains(&b.restitution)
                    || !(0. ..=2.).contains(&b.friction)
            })
        {
            return Err("Invalid box collider".into());
        }
        Ok(())
    }
}

impl Scene {
    pub fn validate_box_colliders(&self) -> Result<(), String> {
        if self.box_colliders.len() > 4096 {
            return Err("Too many box colliders".into());
        }
        let objects: std::collections::HashMap<_, _> =
            self.objects.iter().map(|o| (o.id, o)).collect();
        let parents: HashSet<_> = self.objects.iter().filter_map(|o| o.parent).collect();
        let mut seen = HashSet::new();
        for collider in &self.box_colliders {
            collider.validate()?;
            let Some(object) = objects.get(&collider.object) else {
                return Err("Missing collider object".into());
            };
            if !seen.insert(collider.object) {
                return Err("Missing object or duplicate box collider".into());
            }
            if collider.body.is_some()
                && (object.mesh.is_some_and(|id| self.terrain(id).is_some())
                    || object.parent.is_some()
                    || parents.contains(&object.id)
                    || object.transform.rotation.iter().any(|v| *v != 0.)
                    || object
                        .transform
                        .scale
                        .iter()
                        .any(|v| !(0.001..=1000.).contains(v))
                    || (0..3).any(|i| {
                        !(0.001..=1000.)
                            .contains(&(collider.half_extents[i] * object.transform.scale[i]))
                    })
                    || object
                        .transform
                        .position
                        .iter()
                        .any(|v| !v.is_finite() || v.abs() > 1e6))
            {
                return Err("Dynamic boxes require an unrotated leaf root with positive scale and no terrain".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prefab::Prefab, scene_io, SceneObject, Transform};

    #[test]
    fn collider_scene_and_linked_prefab_round_trip() {
        let mut source = Scene::default();
        source.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform::default(),
        });
        source.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: None,
        });
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        let root = prefab
            .instantiate_linked(&mut scene, Transform::default(), "box.gana-prefab".into())
            .unwrap();
        assert_eq!(scene.box_colliders[0].object, root);
        scene.box_colliders[0].trigger = true;
        assert_eq!(scene.prefab_override_count(root).unwrap(), 1);
        let restored = scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap();
        assert_eq!(restored, scene);
        prefab.sync_linked(&mut scene, root, false).unwrap();
        assert!(scene.box_colliders[0].trigger);
        prefab.sync_linked(&mut scene, root, true).unwrap();
        assert!(!scene.box_colliders[0].trigger);
        let applied = prefab.apply_linked(&scene, root).unwrap();
        assert_eq!(applied, prefab);
        scene.box_colliders.push(scene.box_colliders[0]);
        assert!(scene_io::encode(&scene).is_err());
    }

    #[test]
    fn legacy_prefab_members_load_without_collider_overrides() {
        let mut source = Scene::default();
        source.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform::default(),
        });
        let prefab = Prefab::from_scene(&source, 1).unwrap();
        let mut scene = Scene::default();
        prefab
            .instantiate_linked(&mut scene, Transform::default(), "box.gana-prefab".into())
            .unwrap();
        let current = scene_io::encode(&scene).unwrap();
        let legacy = current
            .lines()
            .filter(|line| {
                !line.starts_with("environment-light ") && !line.starts_with("post-processing ")
            })
            .map(|line| {
                if line == "gana-scene 39" {
                    "gana-scene 19"
                } else if line.starts_with("prefab-member ") {
                    line.rsplitn(3, ' ').last().unwrap()
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(scene_io::decode(&legacy).unwrap(), scene);
    }

    #[test]
    fn dynamic_box_settings_round_trip_and_reject_invalid_transforms() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Dynamic".into(),
            transform: Transform::default(),
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody {
                mass: 4.,
                restitution: 0.7,
                friction: 0.3,
            }),
        });
        let text = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
        let prefab = Prefab::from_scene(&scene, 1).unwrap();
        let mut instance = Scene::default();
        let root = prefab
            .instantiate_linked(&mut instance, Transform::default(), "body.prefab".into())
            .unwrap();
        instance.box_colliders[0].body.as_mut().unwrap().mass = 8.;
        assert_eq!(instance.prefab_override_count(root).unwrap(), 1);
        prefab.sync_linked(&mut instance, root, true).unwrap();
        assert_eq!(instance.box_colliders[0].body, scene.box_colliders[0].body);
        scene.objects[0].transform.rotation[1] = 10.;
        assert!(scene_io::encode(&scene).is_err());
        scene.objects[0].transform.rotation[1] = 0.;
        scene.box_colliders[0].trigger = true;
        assert!(scene_io::encode(&scene).is_err());
    }
}
