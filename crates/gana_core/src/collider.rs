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

/// Authored center-distance interval between box colliders, at least one dynamic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxDistanceLimit {
    pub a: u64,
    pub b: u64,
    pub min_distance: f32,
    pub max_distance: f32,
}

impl Scene {
    pub fn validate_box_distance_limits(&self) -> Result<(), String> {
        if self.box_distance_limits.len() > 1024 {
            return Err("Too many box distance limits".into());
        }
        let bodies: std::collections::HashMap<_, _> = self
            .box_colliders
            .iter()
            .filter(|c| !c.trigger)
            .map(|c| (c.object, c.body.is_some()))
            .collect();
        let mut pairs = HashSet::new();
        for limit in &self.box_distance_limits {
            if limit.a == limit.b
                || !bodies.contains_key(&limit.a)
                || !bodies.contains_key(&limit.b)
                || !(bodies.get(&limit.a) == Some(&true) || bodies.get(&limit.b) == Some(&true))
                || !(0.001..=1e6).contains(&limit.min_distance)
                || !(limit.min_distance..=1e6).contains(&limit.max_distance)
                || !pairs.insert((limit.a.min(limit.b), limit.a.max(limit.b)))
            {
                return Err("Invalid or duplicate box distance limit".into());
            }
        }
        Ok(())
    }
}

/// Approximate vertical displacement and drag for an axis-aligned box in water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buoyancy {
    pub density_ratio: f32,
    /// Linear damping rate when fully submerged, in inverse seconds.
    pub drag: f32,
}

impl Default for Buoyancy {
    fn default() -> Self {
        Self {
            density_ratio: 1.,
            drag: 2.,
        }
    }
}

impl Buoyancy {
    pub fn validate(self) -> Result<(), String> {
        if !(0. ..=10.).contains(&self.density_ratio) || !(0. ..=100.).contains(&self.drag) {
            return Err("Invalid buoyancy settings".into());
        }
        Ok(())
    }
}

/// Translational dynamics settings for a root box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxBody {
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
    pub buoyancy: Option<Buoyancy>,
}

impl Default for BoxBody {
    fn default() -> Self {
        Self {
            mass: 1.,
            restitution: 0.,
            friction: 0.5,
            buoyancy: None,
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
                    || b.buoyancy.is_some_and(|v| v.validate().is_err())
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

    fn limited_scene() -> Scene {
        let mut scene = Scene::default();
        for (id, x) in [(1, 1.), (2, 4.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [x, 0., 1.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: Some(BoxBody::default()),
            });
        }
        scene.box_distance_limits.push(BoxDistanceLimit {
            a: 1,
            b: 2,
            min_distance: 2.,
            max_distance: 5.,
        });
        scene
    }

    #[test]
    fn authored_distance_limits_round_trip_and_validate() {
        let mut scene = limited_scene();
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 55\n"));
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let bundle =
            std::env::temp_dir().join(format!("gana-limit-bundle-{}-{nonce}", std::process::id()));
        scene_io::save_bundle(&bundle, &scene).unwrap();
        assert_eq!(scene_io::load_bundle(&bundle).unwrap(), scene);
        std::fs::remove_file(bundle.join("scene.gana-scene")).unwrap();
        std::fs::remove_dir(bundle).unwrap();
        assert!(scene_io::decode(
            &encoded.replace("box-distance-limit 1 2 2 5", "box-distance-limit 1 2 NaN 5")
        )
        .is_err());
        scene.box_distance_limits.push(BoxDistanceLimit {
            a: 2,
            b: 1,
            min_distance: 2.,
            max_distance: 5.,
        });
        assert!(scene_io::encode(&scene).is_err());
        scene.box_distance_limits.pop();
        scene.box_colliders[1].body = None;
        assert!(scene.validate_box_distance_limits().is_ok());
        assert_eq!(
            scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
            scene
        );
        scene.box_colliders[0].body = None;
        assert!(scene.validate_box_distance_limits().is_err());
    }

    #[test]
    fn authored_distance_limits_survive_partitioning_and_reject_cross_cell_links() {
        let mut scene = limited_scene();
        let split = crate::WorldSceneCells::split(&scene, 10.).unwrap();
        let combined =
            crate::WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined.box_distance_limits, scene.box_distance_limits);
        assert!(Prefab::from_scene(&scene, 1).is_err());
        scene.objects[1].transform.position[0] = 12.;
        assert!(crate::WorldSceneCells::split(&scene, 10.).is_err());
    }

    #[test]
    fn buoyancy_round_trips_and_legacy_bodies_remain_dry() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Box".into(),
            transform: Transform::default(),
        });
        scene.box_colliders.push(BoxCollider {
            object: 1,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(BoxBody {
                buoyancy: Some(Buoyancy::default()),
                ..Default::default()
            }),
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let line = encoded
            .lines()
            .find(|l| l.starts_with("box-buoyancy "))
            .unwrap();
        assert!(scene_io::decode(&format!("{encoded}\n{line}\n")).is_err());
        assert!(scene_io::decode(&encoded.replace(line, "box-buoyancy 1 NaN 2")).is_err());
        let legacy = encoded
            .replace("gana-scene 53", "gana-scene 40")
            .replace(line, "");
        let restored = scene_io::decode(&legacy).unwrap();
        assert!(restored.box_colliders[0].body.unwrap().buoyancy.is_none());
        assert_ne!(
            crate::prefab::collider_hash(scene.box_colliders.first()),
            crate::prefab::collider_hash(restored.box_colliders.first())
        );
    }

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
                if line == "gana-scene 53" {
                    "gana-scene 19"
                } else if line.starts_with("prefab-member ") {
                    line.rsplitn(6, ' ').last().unwrap()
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
                buoyancy: Some(Buoyancy {
                    density_ratio: 1.5,
                    drag: 3.,
                }),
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
