use crate::{SimulationLod, SimulationLodConfig, SimulationStep, SimulationTier};
use gana_core::Scene;
use std::collections::{BTreeMap, BTreeSet};

/// Distance scheduling for explicitly registered scene objects. Physics remains on its fixed step.
pub struct SceneSimulationLod {
    scheduler: SimulationLod,
    objects: BTreeSet<u64>,
}

fn positions(scene: &Scene) -> Result<BTreeMap<u64, [f64; 2]>, String> {
    let transforms = scene.world_transforms()?;
    Ok(scene
        .objects
        .iter()
        .zip(transforms)
        .map(|(o, t)| {
            (
                o.id,
                [f64::from(t.translation[0]), f64::from(t.translation[2])],
            )
        })
        .collect())
}

impl SceneSimulationLod {
    pub fn new(config: SimulationLodConfig) -> Result<Self, String> {
        Ok(Self {
            scheduler: SimulationLod::new(config)?,
            objects: BTreeSet::new(),
        })
    }

    pub fn register(&mut self, scene: &Scene, id: u64) -> Result<(), String> {
        let position = *positions(scene)?
            .get(&id)
            .ok_or("Missing simulation object")?;
        self.scheduler.insert(id, position)?;
        self.objects.insert(id);
        Ok(())
    }

    /// Reconcile an explicit set of scene objects, retaining schedules for existing objects.
    /// Invalid IDs or duplicates leave the current registration unchanged.
    pub fn set_objects(&mut self, scene: &Scene, ids: &[u64]) -> Result<(), String> {
        let positions = positions(scene)?;
        let wanted: BTreeSet<_> = ids.iter().copied().collect();
        if wanted.len() != ids.len()
            || wanted
                .iter()
                .any(|id| *id == 0 || !positions.contains_key(id))
        {
            return Err("Invalid or duplicate simulation object".into());
        }
        for id in self.objects.difference(&wanted) {
            self.scheduler.remove(*id);
        }
        for id in wanted.difference(&self.objects) {
            self.scheduler.insert(*id, positions[id])?;
        }
        self.objects = wanted;
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.objects.remove(&id);
        self.scheduler.remove(id)
    }

    pub fn tier(&self, id: u64) -> Option<SimulationTier> {
        self.scheduler.tier(id)
    }

    /// Refresh world positions, including parent transforms, before scheduling one fixed tick.
    pub fn advance(
        &mut self,
        scene: &Scene,
        observer: [f64; 2],
    ) -> Result<Vec<SimulationStep>, String> {
        if !observer.iter().all(|v| v.is_finite()) {
            return Err("Invalid simulation observer".into());
        }
        let positions = positions(scene)?;
        if self.objects.iter().any(|id| !positions.contains_key(id)) {
            return Err("Registered simulation object was removed".into());
        }
        for id in &self.objects {
            self.scheduler.move_entity(*id, positions[id])?;
        }
        self.scheduler.advance(observer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};
    #[test]
    fn follows_parent_motion_and_requires_explicit_removal() {
        let mut scene = Scene::default();
        for (id, parent) in [(1, None), (2, Some(1))] {
            scene.objects.push(SceneObject {
                id,
                parent,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform::default(),
            });
        }
        let mut lod = SceneSimulationLod::new(SimulationLodConfig::default()).unwrap();
        lod.register(&scene, 2).unwrap();
        assert_eq!(
            lod.advance(&scene, [0., 0.]).unwrap()[0].tier,
            SimulationTier::Full
        );
        scene.objects[0].transform.position[0] = 1000.;
        assert!(lod.advance(&scene, [0., 0.]).unwrap().is_empty());
        assert_eq!(lod.tier(2), Some(SimulationTier::Sleeping));
        scene.objects.pop();
        assert!(lod.advance(&scene, [0., 0.]).is_err());
        assert!(lod.remove(2));
        assert!(lod.advance(&scene, [0., 0.]).unwrap().is_empty());
    }

    #[test]
    fn reconciles_registered_objects_without_resetting_existing_schedules() {
        let mut scene = Scene::default();
        for id in 1..=2 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform::default(),
            });
        }
        let mut lod = SceneSimulationLod::new(SimulationLodConfig::default()).unwrap();
        lod.set_objects(&scene, &[1]).unwrap();
        assert_eq!(lod.advance(&scene, [0., 0.]).unwrap().len(), 1);
        assert!(lod.set_objects(&scene, &[2, 3]).is_err());
        assert!(lod.set_objects(&scene, &[1, 1]).is_err());
        assert_eq!(lod.tier(1), Some(SimulationTier::Full));
        lod.set_objects(&scene, &[1, 2]).unwrap();
        let steps = lod.advance(&scene, [0., 0.]).unwrap();
        assert_eq!(steps.len(), 2);
        lod.set_objects(&scene, &[2]).unwrap();
        assert_eq!(lod.tier(1), None);
    }
}
