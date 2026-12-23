use crate::{Affine, Scene, Transform};
use std::{collections::HashMap, sync::Arc};

/// Reuse world transforms until object order, parenting or local poses change.
#[derive(Default)]
pub struct WorldTransformCache {
    inputs: Vec<(u64, Option<u64>, Transform)>,
    world: Option<Arc<[Affine]>>,
}

impl WorldTransformCache {
    pub fn clear(&mut self) {
        self.inputs.clear();
        self.world = None;
    }

    pub fn resolve(&mut self, scene: &Scene) -> Result<Arc<[Affine]>, String> {
        if self.inputs.len() == scene.objects.len()
            && self
                .inputs
                .iter()
                .zip(&scene.objects)
                .all(|((id, parent, transform), object)| {
                    *id == object.id && *parent == object.parent && *transform == object.transform
                })
        {
            if let Some(world) = &self.world {
                return Ok(world.clone());
            }
        }
        // Commit the cache only after validation succeeds.
        let world: Arc<[Affine]> = scene.world_transforms()?.into();
        self.inputs = scene
            .objects
            .iter()
            .map(|object| (object.id, object.parent, object.transform.clone()))
            .collect();
        self.world = Some(world.clone());
        Ok(world)
    }
}

impl Scene {
    fn indices(&self) -> Result<HashMap<u64, usize>, String> {
        let mut ids = HashMap::with_capacity(self.objects.len());
        for (i, o) in self.objects.iter().enumerate() {
            if o.id == 0 || ids.insert(o.id, i).is_some() {
                return Err("Object IDs must be nonzero and unique".into());
            }
        }
        Ok(ids)
    }
    /// Parent-first depth-first order, preserving sibling insertion order.
    pub fn hierarchy_order(&self) -> Result<Vec<(usize, usize)>, String> {
        let ids = self.indices()?;
        self.order_with(&ids)
    }
    fn order_with(&self, ids: &HashMap<u64, usize>) -> Result<Vec<(usize, usize)>, String> {
        let mut children = vec![Vec::new(); self.objects.len()];
        let mut roots = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            if let Some(parent) = o.parent {
                let &p = ids.get(&parent).ok_or("Parent object does not exist")?;
                children[p].push(i);
            } else {
                roots.push(i);
            }
        }
        let mut stack: Vec<_> = roots.into_iter().rev().map(|i| (i, 0)).collect();
        let mut order = Vec::with_capacity(self.objects.len());
        while let Some((i, depth)) = stack.pop() {
            order.push((i, depth));
            stack.extend(children[i].iter().rev().map(|&child| (child, depth + 1)));
        }
        if order.len() != self.objects.len() {
            return Err("Scene hierarchy contains a cycle".into());
        }
        Ok(order)
    }
    pub fn world_transforms(&self) -> Result<Vec<Affine>, String> {
        let ids = self.indices()?;
        let order = self.order_with(&ids)?;
        let mut world = vec![Affine::default(); self.objects.len()];
        for (i, _) in order {
            let object = &self.objects[i];
            let local = Affine::from_transform(&object.transform);
            world[i] = if let Some(parent) = object.parent {
                world[ids[&parent]].compose(local)
            } else {
                local
            };
            if !world[i].matrix().iter().all(|v| v.is_finite()) {
                return Err("World transform overflow".into());
            }
        }
        Ok(world)
    }
    pub fn next_id(&self) -> Option<u64> {
        self.objects
            .iter()
            .map(|o| o.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
    }
    /// Reparent with the local transform unchanged. Returns an error without modifying the scene on cycles.
    pub fn reparent(&mut self, child: u64, parent: Option<u64>) -> Result<(), String> {
        let ids = self.indices()?;
        let &index = ids.get(&child).ok_or("Child object does not exist")?;
        let mut cursor = parent;
        let mut remaining = self.objects.len();
        while let Some(id) = cursor {
            if id == child || remaining == 0 {
                return Err("Parenting would create a cycle".into());
            }
            let &p = ids.get(&id).ok_or("Parent object does not exist")?;
            cursor = self.objects[p].parent;
            remaining -= 1;
        }
        let previous = self.objects[index].parent;
        self.objects[index].parent = parent;
        if let Err(error) = self.world_transforms() {
            self.objects[index].parent = previous;
            return Err(error);
        }
        Ok(())
    }
    /// Reparent while retaining the child's world pose, including its subtree.
    /// Reject transforms that require shear or a singular parent without changing the scene.
    pub fn reparent_preserving_world(
        &mut self,
        child: u64,
        parent: Option<u64>,
    ) -> Result<(), String> {
        let ids = self.indices()?;
        let &index = ids.get(&child).ok_or("Child object does not exist")?;
        let old_parent = self.objects[index].parent;
        let old_transform = self.objects[index].transform.clone();
        let before = self.world_transforms()?;
        if old_parent == parent {
            return Ok(());
        }
        let parent_world = match parent {
            Some(id) => {
                let &p = ids.get(&id).ok_or("Parent object does not exist")?;
                before[p]
                    .inverse()
                    .ok_or("Parent transform is not invertible")?
            }
            None => Affine::default(),
        };
        let local = parent_world.compose(before[index]).to_transform()?;
        self.objects[index].transform = local;
        if let Err(error) = self.reparent(child, parent) {
            self.objects[index].transform = old_transform;
            return Err(error);
        }
        let valid = self.world_transforms().is_ok_and(|after| {
            before
                .iter()
                .zip(after)
                .all(|(a, b)| a.approximately_equals(b))
        });
        if !valid {
            self.objects[index].parent = old_parent;
            self.objects[index].transform = old_transform;
            return Err("Cannot preserve world transforms accurately under this parent".into());
        }
        Ok(())
    }
    pub fn subtree(&self, root: u64) -> Result<Vec<usize>, String> {
        let order = self.hierarchy_order()?;
        let mut included = std::collections::HashSet::new();
        let mut result = Vec::new();
        for (i, _) in order {
            let o = &self.objects[i];
            if o.id == root || o.parent.is_some_and(|p| included.contains(&p)) {
                included.insert(o.id);
                result.push(i);
            }
        }
        if result.is_empty() {
            return Err("Object does not exist".into());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SceneObject, Transform};
    fn object(id: u64, parent: Option<u64>, x: f32) -> SceneObject {
        SceneObject {
            id,
            parent,
            mesh: None,
            material: None,
            name: format!("Object {id}"),
            transform: Transform {
                position: [x, 0., 0.],
                ..Transform::default()
            },
        }
    }
    #[test]
    fn world_cache_reuses_metadata_changes_and_invalidates_pose_and_order() {
        let mut scene = Scene {
            objects: vec![object(1, None, 3.), object(2, Some(1), 2.)],
            ..Scene::default()
        };
        let mut cache = WorldTransformCache::default();
        let first = cache.resolve(&scene).unwrap();
        scene.objects[0].name = "Renamed".into();
        assert!(Arc::ptr_eq(&first, &cache.resolve(&scene).unwrap()));
        scene.objects[0].transform.position[0] = 7.;
        let moved = cache.resolve(&scene).unwrap();
        assert!(!Arc::ptr_eq(&first, &moved));
        assert_eq!(moved[1].translation, [9., 0., 0.]);
        assert_eq!(first[1].translation, [5., 0., 0.]);
        scene.objects.swap(0, 1);
        let reordered = cache.resolve(&scene).unwrap();
        assert_eq!(reordered[0].translation, [9., 0., 0.]);
        cache.clear();
        assert!(!Arc::ptr_eq(&reordered, &cache.resolve(&scene).unwrap()));
    }

    #[test]
    fn world_cache_keeps_last_valid_result_after_invalid_scene() {
        let mut scene = Scene {
            objects: vec![object(1, None, 3.), object(2, Some(1), 2.)],
            ..Scene::default()
        };
        let mut cache = WorldTransformCache::default();
        let valid = cache.resolve(&scene).unwrap();
        scene.objects[0].parent = Some(2);
        assert!(cache.resolve(&scene).is_err());
        scene.objects[0].parent = None;
        assert!(Arc::ptr_eq(&valid, &cache.resolve(&scene).unwrap()));
        scene.objects[0].transform.position[0] = f32::INFINITY;
        assert!(cache.resolve(&scene).is_err());
    }
    #[test]
    fn hierarchy_composes_and_rejects_cycles() {
        let mut scene = Scene {
            objects: vec![object(2, Some(1), 2.), object(1, None, 3.)],
            ..Scene::default()
        };
        assert_eq!(scene.hierarchy_order().unwrap(), vec![(1, 0), (0, 1)]);
        assert_eq!(
            scene.world_transforms().unwrap()[0].translation,
            [5., 0., 0.]
        );
        assert!(scene.reparent(1, Some(2)).is_err());
        assert_eq!(scene.objects[1].parent, None);
        scene.reparent(2, None).unwrap();
        assert_eq!(
            scene.world_transforms().unwrap()[0].translation,
            [2., 0., 0.]
        );
    }
    #[test]
    fn reparent_preserves_world_and_descendants() {
        let mut scene = Scene {
            objects: vec![
                object(1, None, 3.),
                object(2, None, 8.),
                object(3, Some(1), 2.),
                object(4, Some(3), 1.),
            ],
            ..Scene::default()
        };
        scene.objects[0].transform.rotation = [15., 35., 10.];
        scene.objects[0].transform.scale = [2.; 3];
        scene.objects[1].transform.rotation = [5., -20., 30.];
        scene.objects[1].transform.scale = [3.; 3];
        let before = scene.world_transforms().unwrap();
        scene.reparent_preserving_world(3, Some(2)).unwrap();
        assert_eq!(scene.objects[2].parent, Some(2));
        for (a, b) in before.iter().zip(scene.world_transforms().unwrap()) {
            assert!(a.approximately_equals(b));
        }
        scene.reparent_preserving_world(3, None).unwrap();
        for (a, b) in before.iter().zip(scene.world_transforms().unwrap()) {
            assert!(a.approximately_equals(b));
        }
    }

    #[test]
    fn reparent_world_rejects_invalid_or_sheared_results_atomically() {
        let mut scene = Scene {
            objects: vec![
                object(1, None, 0.),
                object(2, None, 0.),
                object(3, Some(2), 0.),
            ],
            ..Scene::default()
        };
        scene.objects[0].transform.scale = [2., 1., 1.];
        scene.objects[1].transform.rotation = [0., 0., 45.];
        let original = scene.clone();
        assert!(scene.reparent_preserving_world(2, Some(1)).is_err());
        assert_eq!(scene, original);
        assert!(scene.reparent_preserving_world(2, Some(3)).is_err());
        assert_eq!(scene, original);
        assert!(scene.reparent_preserving_world(2, Some(99)).is_err());
        assert_eq!(scene, original);
        scene.objects[0].transform.scale[0] = 0.;
        let original = scene.clone();
        assert!(scene.reparent_preserving_world(2, Some(1)).is_err());
        assert_eq!(scene, original);
    }
    #[test]
    fn detects_missing_duplicate_and_cyclic_ids() {
        for objects in [
            vec![object(1, Some(9), 0.)],
            vec![object(1, None, 0.), object(1, None, 0.)],
            vec![object(1, Some(2), 0.), object(2, Some(1), 0.)],
        ] {
            assert!(Scene {
                objects,
                ..Scene::default()
            }
            .world_transforms()
            .is_err());
        }
    }
}
