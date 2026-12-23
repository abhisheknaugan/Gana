use crate::{BehaviorNodeDebug, BehaviorTree};
use std::collections::VecDeque;

/// A node's change between two observed simulation ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BehaviorChange {
    pub tick: u64,
    pub node: usize,
    pub previous: Option<BehaviorNodeDebug>,
    pub current: BehaviorNodeDebug,
}

/// Bounded tick-boundary history for a single behavior tree.
/// Intermediate transitions within a tick are not recorded.
pub struct BehaviorHistory {
    capacity: usize,
    last_tick: Option<u64>,
    previous: Vec<BehaviorNodeDebug>,
    changes: VecDeque<BehaviorChange>,
}

impl BehaviorHistory {
    pub fn new(capacity: usize) -> Result<Self, String> {
        if !(1..=65536).contains(&capacity) {
            return Err("Invalid behavior history capacity".into());
        }
        Ok(Self {
            capacity,
            last_tick: None,
            previous: Vec::new(),
            changes: VecDeque::new(),
        })
    }

    pub fn capture(&mut self, tick: u64, tree: &BehaviorTree) -> Result<(), String> {
        if self.last_tick.is_some_and(|last| tick <= last) {
            return Err("Behavior history ticks must increase".into());
        }
        let nodes = tree.debug_nodes();
        if self.last_tick.is_some() && self.previous.len() != nodes.len() {
            return Err("Behavior tree size changed; clear history first".into());
        }
        for &current in &nodes {
            let previous = self.previous.get(current.node).copied();
            if previous == Some(current) || (previous.is_none() && current.status.is_none()) {
                continue;
            }
            if self.changes.len() == self.capacity {
                self.changes.pop_front();
            }
            self.changes.push_back(BehaviorChange {
                tick,
                node: current.node,
                previous,
                current,
            });
        }
        self.previous = nodes;
        self.last_tick = Some(tick);
        Ok(())
    }

    pub fn changes(&self) -> impl DoubleEndedIterator<Item = &BehaviorChange> + ExactSizeIterator {
        self.changes.iter()
    }

    pub fn clear(&mut self) {
        self.last_tick = None;
        self.previous.clear();
        self.changes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BehaviorContext, BehaviorNode, BehaviorStatus};

    struct Context;
    impl BehaviorContext for Context {
        fn condition(&mut self, _: &str) -> bool {
            true
        }
        fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
            BehaviorStatus::Running
        }
    }

    #[test]
    fn history_bounds_changes_and_rejects_repeated_ticks() {
        let mut tree = BehaviorTree::new(vec![BehaviorNode::Wait(1.)]).unwrap();
        let mut history = BehaviorHistory::new(2).unwrap();
        tree.tick(0.25, &mut Context).unwrap();
        history.capture(1, &tree).unwrap();
        assert!(history.capture(1, &tree).is_err());
        tree.tick(0.25, &mut Context).unwrap();
        history.capture(2, &tree).unwrap();
        tree.tick(0.5, &mut Context).unwrap();
        history.capture(3, &tree).unwrap();
        assert_eq!(
            history.changes().map(|c| c.tick).collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(
            history.changes().last().unwrap().current.status,
            Some(BehaviorStatus::Success)
        );
        history.clear();
        assert_eq!(history.changes().len(), 0);
        history.capture(0, &tree).unwrap();
    }
}
