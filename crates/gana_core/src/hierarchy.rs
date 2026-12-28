use crate::{Affine, Scene, Transform};
use std::{collections::HashMap, sync::Arc};

/// Reuse world transforms until object order, parenting or local poses change.
#[derive(Clone, Debug, Default)]
pub struct WorldTransformCache {
    inputs: Vec<(u64, Option<u64>, Transform)>,
    parents: Vec<Option<usize>>,
    order: Vec<usize>,
    world: Option<Arc<[Affine]>>,
    update: WorldTransformUpdate,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorldTransformUpdate {
    #[default]
    Invalid,
    Cached,
    Incremental {
        recomposed: usize,
    },
    Rebuilt {
        objects: usize,
    },
}

fn compose_world(parent: Option<Affine>, transform: &Transform, id: u64) -> Result<Affine, String> {
    let local = Affine::from_transform(transform);
    let world = parent.map_or(local, |p| p.compose(local));
    if !world.matrix().iter().all(|v| v.is_finite()) {
        return Err(format!("World transform overflow for object {id}"));
    }
    Ok(world)
}

impl WorldTransformCache {
    pub fn clear(&mut self) {
        self.inputs.clear();
        self.parents.clear();
        self.order.clear();
        self.world = None;
        self.update = WorldTransformUpdate::Invalid;
    }

    /// Describes the most recent resolve, including rejected scene changes.
    pub fn last_update(&self) -> WorldTransformUpdate {
        self.update
    }

    pub fn resolve(&mut self, scene: &Scene) -> Result<Arc<[Affine]>, String> {
        self.update = WorldTransformUpdate::Invalid;
        let same_layout = self.world.is_some()
            && self.inputs.len() == scene.objects.len()
            && self
                .inputs
                .iter()
                .zip(&scene.objects)
                .all(|((id, parent, _), object)| *id == object.id && *parent == object.parent);
        if same_layout {
            if self
                .inputs
                .iter()
                .zip(&scene.objects)
                .all(|((_, _, transform), object)| *transform == object.transform)
            {
                self.update = WorldTransformUpdate::Cached;
                return Ok(self.world.as_ref().unwrap().clone());
            }
            // Work on a copy so existing snapshots and the last valid cache survive errors.
            let mut world = self.world.as_ref().unwrap().to_vec();
            let mut changed = vec![false; world.len()];
            let mut recomposed = 0;
            for &i in &self.order {
                let parent = self.parents[i];
                if self.inputs[i].2 != scene.objects[i].transform
                    || parent.is_some_and(|p| changed[p])
                {
                    world[i] = compose_world(
                        parent.map(|p| world[p]),
                        &scene.objects[i].transform,
                        scene.objects[i].id,
                    )?;
                    changed[i] = true;
                    recomposed += 1;
                }
            }
            for (input, object) in self.inputs.iter_mut().zip(&scene.objects) {
                input.2 = object.transform.clone();
            }
            let world: Arc<[Affine]> = world.into();
            self.world = Some(world.clone());
            self.update = WorldTransformUpdate::Incremental { recomposed };
            return Ok(world);
        }
        let ids = scene.indices()?;
        let order: Vec<_> = scene
            .order_with(&ids)?
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        let parents: Vec<_> = scene
            .objects
            .iter()
            .map(|o| o.parent.map(|id| ids[&id]))
            .collect();
        let mut world = vec![Affine::default(); scene.objects.len()];
        for &i in &order {
            world[i] = compose_world(
                parents[i].map(|p| world[p]),
                &scene.objects[i].transform,
                scene.objects[i].id,
            )?;
        }
        // Commit the cache only after validation succeeds.
        let world: Arc<[Affine]> = world.into();
        self.inputs = scene
            .objects
            .iter()
            .map(|object| (object.id, object.parent, object.transform.clone()))
            .collect();
        self.parents = parents;
        self.order = order;
        self.world = Some(world.clone());
        self.update = WorldTransformUpdate::Rebuilt {
            objects: scene.objects.len(),
        };
        Ok(world)
    }
}

impl Scene {
    fn indices(&self) -> Result<HashMap<u64, usize>, String> {
        let mut ids = HashMap::with_capacity(self.objects.len());
        for (i, o) in self.objects.iter().enumerate() {
            if o.id == 0 {
                return Err(format!("Object at index {i} has ID zero"));
            }
            if let Some(previous) = ids.insert(o.id, i) {
                return Err(format!(
                    "Duplicate object ID {} at indices {previous} and {i}",
                    o.id
                ));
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
                let &p = ids
                    .get(&parent)
                    .ok_or_else(|| format!("Object {} refers to missing parent {parent}", o.id))?;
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
            // An unvisited object may descend from a cycle. Follow its parents
            // until an actual cycle member is found.
            let mut visited = vec![false; self.objects.len()];
            for &(i, _) in &order {
                visited[i] = true;
            }
            let mut cursor = visited.iter().position(|&v| !v).unwrap();
            let mut seen = std::collections::HashSet::new();
            while seen.insert(cursor) {
                cursor = ids[&self.objects[cursor]
                    .parent
                    .expect("unvisited object has a parent")];
            }
            return Err(format!(
                "Scene hierarchy contains a cycle at object {}",
                self.objects[cursor].id
            ));
        }
        Ok(order)
    }
    pub fn world_transforms(&self) -> Result<Vec<Affine>, String> {
        let ids = self.indices()?;
        let order = self.order_with(&ids)?;
        let mut world = vec![Affine::default(); self.objects.len()];
        for (i, _) in order {
            let object = &self.objects[i];
            world[i] = compose_world(
                object.parent.map(|parent| world[ids[&parent]]),
                &object.transform,
                object.id,
            )?;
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
        if parent.is_some() {
            self.organization.objects.remove(&child);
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
        let old_folder = self.organization.objects.get(&child).copied();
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
            if let Some(folder) = old_folder {
                self.organization.objects.insert(child, folder);
            }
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
    fn world_cache_updates_descendants_and_preserves_valid_snapshot_on_overflow() {
        let mut scene = Scene {
            objects: vec![
                object(3, Some(2), 1.),
                object(1, None, 3.),
                object(2, Some(1), 2.),
                object(4, None, 8.),
            ],
            ..Scene::default()
        };
        let mut cache = WorldTransformCache::default();
        let original = cache.resolve(&scene).unwrap();
        scene.objects[1].transform.position[0] = 10.;
        let moved = cache.resolve(&scene).unwrap();
        assert_eq!(moved[0].translation, [13., 0., 0.]);
        assert_eq!(moved[3], original[3]);
        assert_eq!(original[0].translation, [6., 0., 0.]);
        scene.objects[2].transform.scale[0] = f32::INFINITY;
        assert!(cache.resolve(&scene).is_err());
        scene.objects[2].transform.scale[0] = 1.;
        assert!(Arc::ptr_eq(&moved, &cache.resolve(&scene).unwrap()));
        scene.objects[2].parent = Some(4);
        assert_eq!(cache.resolve(&scene).unwrap()[0].translation, [11., 0., 0.]);
    }

    #[test]
    fn world_cache_matches_full_rebuild_across_mixed_edits() {
        let mut scene = Scene {
            objects: (0..64)
                .map(|i| object(i + 1, (i % 8 != 0).then_some(i), i as f32))
                .collect(),
            ..Scene::default()
        };
        let mut cache = WorldTransformCache::default();
        for step in 0..100 {
            let i = (step * 17) % scene.objects.len();
            scene.objects[i].transform.position[1] = step as f32 * 0.25;
            scene.objects[i].transform.rotation[2] = step as f32;
            if step % 7 == 0 {
                scene.objects.swap(0, i);
            }
            let expected = scene.world_transforms().unwrap();
            let actual = cache.resolve(&scene).unwrap();
            assert!(expected
                .iter()
                .zip(actual.iter())
                .all(|(a, b)| a.approximately_equals(*b)));
        }
    }

    #[test]
    fn world_cache_reports_rebuilt_cached_incremental_and_invalid_updates() {
        let mut scene = Scene {
            objects: vec![
                object(1, None, 0.),
                object(2, Some(1), 1.),
                object(3, None, 2.),
            ],
            ..Scene::default()
        };
        let mut cache = WorldTransformCache::default();
        cache.resolve(&scene).unwrap();
        assert_eq!(
            cache.last_update(),
            WorldTransformUpdate::Rebuilt { objects: 3 }
        );
        cache.resolve(&scene).unwrap();
        assert_eq!(cache.last_update(), WorldTransformUpdate::Cached);
        scene.objects[0].transform.position[0] = 1.;
        cache.resolve(&scene).unwrap();
        assert_eq!(
            cache.last_update(),
            WorldTransformUpdate::Incremental { recomposed: 2 }
        );
        scene.objects[0].parent = Some(2);
        assert!(cache.resolve(&scene).is_err());
        assert_eq!(cache.last_update(), WorldTransformUpdate::Invalid);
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

    #[test]
    fn hierarchy_errors_identify_the_affected_objects() {
        let error = |objects| {
            Scene {
                objects,
                ..Scene::default()
            }
            .world_transforms()
            .unwrap_err()
        };
        assert_eq!(
            error(vec![object(0, None, 0.)]),
            "Object at index 0 has ID zero"
        );
        assert_eq!(
            error(vec![object(4, None, 0.), object(4, None, 0.)]),
            "Duplicate object ID 4 at indices 0 and 1"
        );
        assert_eq!(
            error(vec![object(7, Some(99), 0.)]),
            "Object 7 refers to missing parent 99"
        );
        // Object 3 descends from the cycle but is not itself a cycle member.
        assert_eq!(
            error(vec![
                object(3, Some(1), 0.),
                object(1, Some(2), 0.),
                object(2, Some(1), 0.)
            ]),
            "Scene hierarchy contains a cycle at object 1"
        );
        assert_eq!(
            error(vec![object(8, None, f32::INFINITY)]),
            "World transform overflow for object 8"
        );
    }
}
