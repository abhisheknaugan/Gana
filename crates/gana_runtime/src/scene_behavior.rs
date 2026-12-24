use crate::{
    BehaviorMachine, BehaviorMachineCheckpoint, BehaviorMachineLod, BehaviorMachineStep,
    EntityBehaviorContext, SimulationLodConfig, SimulationTier,
};
use gana_core::{Scene, WorldTransformCache};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn positions(scene: &Scene) -> Result<BTreeMap<u64, [f64; 2]>, String> {
    Ok(scene
        .objects
        .iter()
        .zip(scene.world_transforms()?)
        .map(|(object, world)| {
            (
                object.id,
                [
                    f64::from(world.translation[0]),
                    f64::from(world.translation[2]),
                ],
            )
        })
        .collect())
}

/// Associates scheduled behavior machines with stable scene object IDs.
#[derive(Clone)]
pub struct SceneBehaviorMachines {
    machines: BehaviorMachineLod,
    objects: BTreeSet<u64>,
    transforms: WorldTransformCache,
    indices: BTreeMap<u64, usize>,
}

impl SceneBehaviorMachines {
    /// Shift scheduler positions and invalidate cached scene transforms.
    pub(crate) fn shift_origin(&mut self, delta: [f64; 2]) -> Result<(), String> {
        self.machines.shift_origin(delta)?;
        self.transforms.clear();
        Ok(())
    }

    pub fn new(config: SimulationLodConfig, fixed_seconds: f64) -> Result<Self, String> {
        Ok(Self {
            machines: BehaviorMachineLod::new(config, fixed_seconds)?,
            objects: BTreeSet::new(),
            transforms: WorldTransformCache::default(),
            indices: BTreeMap::new(),
        })
    }

    pub fn register(
        &mut self,
        scene: &Scene,
        id: u64,
        machine: BehaviorMachine,
    ) -> Result<(), String> {
        let position = *positions(scene)?
            .get(&id)
            .ok_or("Missing behavior scene object")?;
        self.register_position(id, position, machine)
    }

    pub(crate) fn register_position(
        &mut self,
        id: u64,
        position: [f64; 2],
        machine: BehaviorMachine,
    ) -> Result<(), String> {
        self.machines.insert(id, position, machine)?;
        self.objects.insert(id);
        Ok(())
    }

    pub fn tier(&self, id: u64) -> Option<SimulationTier> {
        self.machines.tier(id)
    }

    pub fn entities(&self) -> impl Iterator<Item = u64> + '_ {
        self.objects.iter().copied()
    }

    /// Save all machine and scheduler state for this scene.
    pub fn encode_checkpoint(&self) -> Result<String, String> {
        self.machines.encode_checkpoint()
    }

    /// Restore matching machines and scheduler state, cancelling current actions.
    pub fn restore_checkpoint(
        &mut self,
        text: &str,
        context: &mut impl EntityBehaviorContext,
    ) -> Result<(), String> {
        self.machines.restore_checkpoint(text, context)
    }

    pub fn checkpoint(&self, id: u64) -> Result<Option<BehaviorMachineCheckpoint>, String> {
        self.machines.checkpoint(id)
    }

    pub fn restore(
        &mut self,
        id: u64,
        checkpoint: &BehaviorMachineCheckpoint,
        context: &mut impl EntityBehaviorContext,
    ) -> Result<bool, String> {
        self.machines.restore(id, checkpoint, context)
    }

    pub fn remove(&mut self, id: u64, context: &mut impl EntityBehaviorContext) -> bool {
        self.objects.remove(&id);
        self.machines.remove(id, context)
    }

    /// Resolve parented world positions before advancing the fixed-step scheduler.
    pub fn tick(
        &mut self,
        scene: &Scene,
        observer: [f64; 2],
        context: &mut impl EntityBehaviorContext,
    ) -> Result<Vec<(u64, BehaviorMachineStep)>, String> {
        if !observer.iter().all(|v| v.is_finite()) {
            return Err("Invalid simulation observer".into());
        }
        let world = self.transforms.resolve(scene)?;
        if self.objects.iter().any(|id| {
            self.indices
                .get(id)
                .and_then(|&i| scene.objects.get(i))
                .is_none_or(|o| o.id != *id)
        }) {
            let indices: BTreeMap<_, _> = scene
                .objects
                .iter()
                .enumerate()
                .map(|(i, o)| (o.id, i))
                .collect();
            if self.objects.iter().any(|id| !indices.contains_key(id)) {
                return Err("Registered behavior object was removed".into());
            }
            self.indices = indices;
        }
        for id in &self.objects {
            let position = world[self.indices[id]].translation;
            self.machines
                .move_entity(*id, [f64::from(position[0]), f64::from(position[2])])?;
        }
        self.machines.tick(observer, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BehaviorMachineState, BehaviorNode, BehaviorStatus, BehaviorTree};
    use gana_core::{SceneObject, Transform};

    #[derive(Default)]
    struct Context {
        aborted: Vec<u64>,
    }
    impl EntityBehaviorContext for Context {
        fn condition(&mut self, _: u64, _: &str) -> bool {
            false
        }
        fn action(&mut self, _: u64, _: &str, _: f64) -> BehaviorStatus {
            BehaviorStatus::Running
        }
        fn abort(&mut self, id: u64, _: &str) {
            self.aborted.push(id);
        }
    }

    #[test]
    fn scene_machines_follow_parent_positions_and_require_explicit_removal() {
        let mut scene = Scene::default();
        for (id, parent) in [(1, None), (2, Some(1))] {
            scene.objects.push(SceneObject {
                id,
                parent,
                name: id.to_string(),
                mesh: None,
                material: None,
                transform: Transform::default(),
            });
        }
        let machine = BehaviorMachine::new(
            vec![BehaviorMachineState {
                name: "idle".into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action("idle".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut machines =
            SceneBehaviorMachines::new(SimulationLodConfig::default(), 1. / 60.).unwrap();
        machines.register(&scene, 2, machine).unwrap();
        let mut context = Context::default();
        assert_eq!(
            machines.tick(&scene, [0., 0.], &mut context).unwrap()[0].0,
            2
        );
        scene.objects[0].transform.position[0] = 1000.;
        assert!(machines
            .tick(&scene, [0., 0.], &mut context)
            .unwrap()
            .is_empty());
        assert_eq!(machines.tier(2), Some(SimulationTier::Sleeping));
        scene.objects.pop();
        assert!(machines.tick(&scene, [0., 0.], &mut context).is_err());
        assert!(machines.remove(2, &mut context));
        assert_eq!(context.aborted, [2]);
    }

    #[test]
    fn cached_scene_bindings_survive_object_reordering() {
        let mut scene = Scene::default();
        for id in [1, 2] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                name: id.to_string(),
                mesh: None,
                material: None,
                transform: Transform::default(),
            });
        }
        let machine = BehaviorMachine::new(
            vec![BehaviorMachineState {
                name: "idle".into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action("idle".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut machines =
            SceneBehaviorMachines::new(SimulationLodConfig::default(), 1. / 60.).unwrap();
        machines.register(&scene, 2, machine).unwrap();
        let mut context = Context::default();
        machines.tick(&scene, [0., 0.], &mut context).unwrap();
        scene.objects.swap(0, 1);
        scene.objects[0].transform.position[0] = 1000.;
        assert!(machines
            .tick(&scene, [0., 0.], &mut context)
            .unwrap()
            .is_empty());
        assert_eq!(machines.tier(2), Some(SimulationTier::Sleeping));
        scene.objects[0].transform.position[0] = 0.;
        assert_eq!(
            machines.tick(&scene, [0., 0.], &mut context).unwrap()[0].0,
            2
        );
    }
}
