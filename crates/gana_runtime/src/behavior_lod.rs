use crate::{
    BehaviorCheckpoint, BehaviorContext, BehaviorStatus, BehaviorTree, SimulationLod,
    SimulationLodConfig, SimulationTier,
};
use std::collections::BTreeMap;

/// World callbacks for distance-scheduled behavior trees.
pub trait EntityBehaviorContext {
    fn condition(&mut self, entity: u64, name: &str) -> bool;
    fn action(&mut self, entity: u64, name: &str, elapsed: f64) -> BehaviorStatus;
    fn abort(&mut self, _entity: u64, _name: &str) {}
}

struct ScopedContext<'a, C> {
    entity: u64,
    context: &'a mut C,
}

impl<C: EntityBehaviorContext> BehaviorContext for ScopedContext<'_, C> {
    fn condition(&mut self, name: &str) -> bool {
        self.context.condition(self.entity, name)
    }
    fn action(&mut self, name: &str, elapsed: f64) -> BehaviorStatus {
        self.context.action(self.entity, name, elapsed)
    }
    fn abort(&mut self, name: &str) {
        self.context.abort(self.entity, name);
    }
}

/// Runs opt-in behavior trees at distance-dependent fixed-tick intervals.
pub struct BehaviorLod {
    scheduler: SimulationLod,
    trees: BTreeMap<u64, BehaviorTree>,
    fixed_seconds: f64,
}

impl BehaviorLod {
    pub fn new(config: SimulationLodConfig, fixed_seconds: f64) -> Result<Self, String> {
        if !fixed_seconds.is_finite() || !(0.000001..=1.).contains(&fixed_seconds) {
            return Err("Invalid behavior fixed step".into());
        }
        Ok(Self {
            scheduler: SimulationLod::new(config)?,
            trees: BTreeMap::new(),
            fixed_seconds,
        })
    }

    pub fn insert(
        &mut self,
        id: u64,
        position: [f64; 2],
        tree: BehaviorTree,
    ) -> Result<(), String> {
        self.scheduler.insert(id, position)?;
        self.trees.insert(id, tree);
        Ok(())
    }

    pub fn move_entity(&mut self, id: u64, position: [f64; 2]) -> Result<(), String> {
        self.scheduler.move_entity(id, position)
    }

    pub fn tier(&self, id: u64) -> Option<SimulationTier> {
        self.scheduler.tier(id)
    }

    pub fn checkpoint(&self, id: u64) -> Result<Option<BehaviorCheckpoint>, String> {
        self.trees
            .get(&id)
            .map(BehaviorTree::checkpoint)
            .transpose()
    }

    /// Restore a scheduled tree without changing its distance tier or position.
    pub fn restore(
        &mut self,
        id: u64,
        checkpoint: &BehaviorCheckpoint,
        context: &mut impl EntityBehaviorContext,
    ) -> Result<bool, String> {
        let Some(tree) = self.trees.get_mut(&id) else {
            return Ok(false);
        };
        tree.restore(
            checkpoint,
            &mut ScopedContext {
                entity: id,
                context,
            },
        )?;
        Ok(true)
    }

    /// Removing a tree aborts any running actions through the supplied context.
    pub fn remove(&mut self, id: u64, context: &mut impl EntityBehaviorContext) -> bool {
        let Some(mut tree) = self.trees.remove(&id) else {
            return false;
        };
        self.scheduler.remove(id);
        tree.reset(&mut ScopedContext {
            entity: id,
            context,
        });
        true
    }

    /// Advance one fixed tick. Sleeping trees retain state and receive no elapsed sleep time.
    pub fn tick(
        &mut self,
        observer: [f64; 2],
        context: &mut impl EntityBehaviorContext,
    ) -> Result<Vec<(u64, BehaviorStatus)>, String> {
        let steps = self.scheduler.advance(observer)?;
        let mut results = Vec::with_capacity(steps.len());
        for step in steps {
            let tree = self.trees.get_mut(&step.id).expect("scheduled tree exists");
            let status = tree.tick(
                self.fixed_seconds * step.elapsed_ticks as f64,
                &mut ScopedContext {
                    entity: step.id,
                    context,
                },
            )?;
            results.push((step.id, status));
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BehaviorNode;

    #[derive(Default)]
    struct Context {
        calls: Vec<(u64, f64)>,
        aborted: Vec<u64>,
    }
    impl EntityBehaviorContext for Context {
        fn condition(&mut self, _: u64, _: &str) -> bool {
            true
        }
        fn action(&mut self, entity: u64, _: &str, elapsed: f64) -> BehaviorStatus {
            self.calls.push((entity, elapsed));
            BehaviorStatus::Running
        }
        fn abort(&mut self, entity: u64, _: &str) {
            self.aborted.push(entity);
        }
    }

    #[test]
    fn distant_trees_receive_elapsed_time_and_abort_on_removal() {
        let config = SimulationLodConfig {
            enter: [10., 20., 30.],
            exit: [12., 22., 32.],
            intervals: [1, 4, 8],
            max_updates: 1,
        };
        let mut lod = BehaviorLod::new(config, 0.25).unwrap();
        lod.insert(
            7,
            [15., 0.],
            BehaviorTree::new(vec![BehaviorNode::Action("walk".into())]).unwrap(),
        )
        .unwrap();
        let mut context = Context::default();
        lod.tick([0., 0.], &mut context).unwrap();
        for _ in 0..4 {
            lod.tick([0., 0.], &mut context).unwrap();
        }
        assert_eq!(context.calls, [(7, 0.25), (7, 1.)]);
        lod.move_entity(7, [100., 0.]).unwrap();
        assert!(lod.tick([0., 0.], &mut context).unwrap().is_empty());
        lod.move_entity(7, [0., 0.]).unwrap();
        lod.tick([0., 0.], &mut context).unwrap();
        assert_eq!(context.calls.last(), Some(&(7, 0.25)));
        assert!(lod.remove(7, &mut context));
        assert_eq!(context.aborted, [7]);
    }

    #[test]
    fn scheduled_tree_restores_its_checkpoint() {
        let config = SimulationLodConfig {
            enter: [10., 20., 30.],
            exit: [12., 22., 32.],
            intervals: [1, 4, 8],
            max_updates: 1,
        };
        let mut lod = BehaviorLod::new(config, 0.25).unwrap();
        lod.insert(
            7,
            [0., 0.],
            BehaviorTree::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
        )
        .unwrap();
        let mut context = Context::default();
        lod.tick([0., 0.], &mut context).unwrap();
        let checkpoint = lod.checkpoint(7).unwrap().unwrap();
        lod.tick([0., 0.], &mut context).unwrap();
        assert!(lod.restore(7, &checkpoint, &mut context).unwrap());
        assert!(!lod.restore(8, &checkpoint, &mut context).unwrap());
        assert!(lod.checkpoint(8).unwrap().is_none());
        assert_eq!(
            lod.tick([0., 0.], &mut context).unwrap(),
            [(7, BehaviorStatus::Running)]
        );
        assert_eq!(
            lod.tick([0., 0.], &mut context).unwrap(),
            [(7, BehaviorStatus::Running)]
        );
        assert_eq!(
            lod.tick([0., 0.], &mut context).unwrap(),
            [(7, BehaviorStatus::Success)]
        );
    }
}
