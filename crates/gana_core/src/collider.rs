use crate::Scene;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCollider {
    pub object: u64,
    /// Half sizes in object-local coordinates, centered on the object origin.
    pub half_extents: [f32; 3],
    pub trigger: bool,
}

impl BoxCollider {
    pub fn validate(&self) -> Result<(), String> {
        if self.object == 0
            || self
                .half_extents
                .iter()
                .any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid box collider".into());
        }
        Ok(())
    }
}

impl Scene {
    pub(crate) fn validate_box_colliders(&self) -> Result<(), String> {
        if self.box_colliders.len() > 4096 {
            return Err("Too many box colliders".into());
        }
        let objects: HashSet<_> = self.objects.iter().map(|o| o.id).collect();
        let mut seen = HashSet::new();
        for collider in &self.box_colliders {
            collider.validate()?;
            if !objects.contains(&collider.object) || !seen.insert(collider.object) {
                return Err("Missing object or duplicate box collider".into());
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
            .map(|line| {
                if line == "gana-scene 20" {
                    "gana-scene 19"
                } else if line.starts_with("prefab-member ") {
                    line.rsplit_once(' ').unwrap().0
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(scene_io::decode(&legacy).unwrap(), scene);
    }
}
