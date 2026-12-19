use crate::{Affine, Scene};
use std::collections::HashMap;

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
