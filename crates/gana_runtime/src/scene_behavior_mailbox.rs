use crate::{BehaviorStatus, EntityBehaviorContext, GraphBehaviorBindings, GraphState};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BehaviorActionEvent {
    Started { entity: u64, name: String },
    Cancelled { entity: u64, name: String },
}

#[derive(Clone, Copy)]
struct ActionInstance {
    status: Option<BehaviorStatus>,
    generation: u64,
}

/// Host-facing bridge for scheduled behavior actions and conditions.
/// Drain events each simulation tick and report completion with finish_action.
#[derive(Clone)]
pub struct SceneBehaviorMailbox {
    conditions: BTreeMap<u64, BTreeMap<String, bool>>,
    actions: BTreeMap<u64, BTreeMap<String, ActionInstance>>,
    next_generation: u64,
    events: VecDeque<BehaviorActionEvent>,
    capacity: usize,
    dropped: u64,
}

impl SceneBehaviorMailbox {
    pub fn new(capacity: usize) -> Result<Self, String> {
        if !(1..=65536).contains(&capacity) {
            return Err("Invalid behavior mailbox capacity".into());
        }
        Ok(Self {
            conditions: BTreeMap::new(),
            actions: BTreeMap::new(),
            next_generation: 1,
            events: VecDeque::new(),
            capacity,
            dropped: 0,
        })
    }

    fn valid(entity: u64, name: &str) -> bool {
        entity != 0
            && !name.trim().is_empty()
            && name.len() <= 256
            && !name.chars().any(char::is_control)
    }

    pub fn set_condition(&mut self, entity: u64, name: &str, value: bool) -> Result<(), String> {
        if !Self::valid(entity, name) {
            return Err("Invalid behavior condition".into());
        }
        let count: usize = self.conditions.values().map(BTreeMap::len).sum();
        if count >= self.capacity
            && !self
                .conditions
                .get(&entity)
                .is_some_and(|c| c.contains_key(name))
        {
            return Err("Behavior condition capacity exceeded".into());
        }
        self.conditions
            .entry(entity)
            .or_default()
            .insert(name.into(), value);
        Ok(())
    }

    /// Copy named visual-script conditions for one entity as a single update.
    pub fn sync_graph(
        &mut self,
        entity: u64,
        bindings: &GraphBehaviorBindings,
        graph: &GraphState,
    ) -> Result<(), String> {
        if entity == 0 {
            return Err("Invalid behavior entity".into());
        }
        let values: Vec<_> = bindings
            .names()
            .map(|name| {
                bindings
                    .evaluate(name, graph)
                    .map(|value| (name.to_string(), value))
                    .ok_or("Invalid graph condition")
            })
            .collect::<Result<_, _>>()?;
        let existing = self.conditions.get(&entity);
        let added = values
            .iter()
            .filter(|(name, _)| existing.is_none_or(|c| !c.contains_key(name)))
            .count();
        let count: usize = self.conditions.values().map(BTreeMap::len).sum();
        if count + added > self.capacity {
            return Err("Behavior condition capacity exceeded".into());
        }
        for (name, value) in values {
            self.conditions
                .entry(entity)
                .or_default()
                .insert(name, value);
        }
        Ok(())
    }

    /// Complete only the action instance originally observed by an asynchronous host.
    pub fn finish_action_instance(
        &mut self,
        entity: u64,
        name: &str,
        generation: u64,
        status: BehaviorStatus,
    ) -> Result<(), String> {
        let current = self
            .actions
            .get(&entity)
            .and_then(|a| a.get(name))
            .ok_or("Unknown behavior action")?;
        if current.generation != generation {
            return Err("Stale behavior action instance".into());
        }
        self.finish_action(entity, name, status)
    }

    /// Complete an action that was previously started. Running is not a completion.
    pub fn finish_action(
        &mut self,
        entity: u64,
        name: &str,
        status: BehaviorStatus,
    ) -> Result<(), String> {
        if status == BehaviorStatus::Running {
            return Err("Expected terminal action status".into());
        }
        let result = self
            .actions
            .get_mut(&entity)
            .and_then(|a| a.get_mut(name))
            .ok_or("Unknown behavior action")?;
        if result.status.is_some() {
            return Err("Behavior action already completed".into());
        }
        result.status = Some(status);
        Ok(())
    }

    pub fn drain_events(&mut self) -> impl Iterator<Item = BehaviorActionEvent> + '_ {
        self.events.drain(..)
    }

    /// Returns and resets the number of lifecycle events lost to a full queue.
    pub fn take_dropped_events(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }

    /// Reconcile host work after a dropped lifecycle event.
    pub fn active_actions(&self) -> impl Iterator<Item = (u64, &str)> {
        self.actions
            .iter()
            .flat_map(|(&entity, actions)| actions.keys().map(move |name| (entity, name.as_str())))
    }

    pub fn remove_entity(&mut self, entity: u64) {
        self.conditions.remove(&entity);
        if let Some(actions) = self.actions.remove(&entity) {
            for name in actions.into_keys() {
                self.emit(BehaviorActionEvent::Cancelled { entity, name });
            }
        }
    }

    /// Pending action instances, including a generation that changes on restart.
    pub fn pending_actions(&self) -> impl Iterator<Item = (u64, &str, u64)> {
        self.actions.iter().flat_map(|(&entity, actions)| {
            actions.iter().filter_map(move |(name, action)| {
                action
                    .status
                    .is_none()
                    .then_some((entity, name.as_str(), action.generation))
            })
        })
    }

    fn emit(&mut self, event: BehaviorActionEvent) {
        if self.events.len() < self.capacity {
            self.events.push_back(event);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

impl EntityBehaviorContext for SceneBehaviorMailbox {
    fn condition(&mut self, entity: u64, name: &str) -> bool {
        self.conditions
            .get(&entity)
            .and_then(|c| c.get(name))
            .copied()
            .unwrap_or(false)
    }

    fn action(&mut self, entity: u64, name: &str, _: f64) -> BehaviorStatus {
        if !Self::valid(entity, name) {
            return BehaviorStatus::Failure;
        }
        if let Some(result) = self.actions.get(&entity).and_then(|a| a.get(name)).copied() {
            if let Some(status) = result.status {
                self.actions.get_mut(&entity).unwrap().remove(name);
                if self.actions[&entity].is_empty() {
                    self.actions.remove(&entity);
                }
                return status;
            }
            return BehaviorStatus::Running;
        }
        let count: usize = self.actions.values().map(BTreeMap::len).sum();
        if count >= self.capacity || self.events.len() >= self.capacity {
            return BehaviorStatus::Failure;
        }
        let Some(next) = self.next_generation.checked_add(1) else {
            return BehaviorStatus::Failure;
        };
        self.actions.entry(entity).or_default().insert(
            name.into(),
            ActionInstance {
                status: None,
                generation: self.next_generation,
            },
        );
        self.next_generation = next;
        self.emit(BehaviorActionEvent::Started {
            entity,
            name: name.into(),
        });
        BehaviorStatus::Running
    }

    fn abort(&mut self, entity: u64, name: &str) {
        if let Some(actions) = self.actions.get_mut(&entity) {
            if actions.remove(name).is_some() {
                if actions.is_empty() {
                    self.actions.remove(&entity);
                }
                self.emit(BehaviorActionEvent::Cancelled {
                    entity,
                    name: name.into(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailbox_routes_conditions_completion_and_cancellation() {
        let mut mailbox = SceneBehaviorMailbox::new(2).unwrap();
        mailbox.set_condition(7, "visible", true).unwrap();
        assert!(mailbox.condition(7, "visible"));
        assert_eq!(mailbox.action(7, "walk", 0.1), BehaviorStatus::Running);
        assert_eq!(mailbox.action(7, "walk", 0.1), BehaviorStatus::Running);
        assert_eq!(
            mailbox.drain_events().collect::<Vec<_>>(),
            [BehaviorActionEvent::Started {
                entity: 7,
                name: "walk".into()
            }]
        );
        mailbox
            .finish_action(7, "walk", BehaviorStatus::Success)
            .unwrap();
        assert!(mailbox
            .finish_action(7, "walk", BehaviorStatus::Failure)
            .is_err());
        assert_eq!(mailbox.action(7, "walk", 0.1), BehaviorStatus::Success);
        mailbox.action(7, "walk", 0.1);
        mailbox.abort(7, "walk");
        assert_eq!(mailbox.drain_events().count(), 2);
        mailbox.remove_entity(7);
        assert!(!mailbox.condition(7, "visible"));
        assert!(mailbox
            .finish_action(7, "walk", BehaviorStatus::Success)
            .is_err());
    }

    #[test]
    fn mailbox_reports_lost_cancellations() {
        let mut mailbox = SceneBehaviorMailbox::new(1).unwrap();
        mailbox.action(1, "walk", 0.);
        mailbox.abort(1, "walk");
        assert_eq!(mailbox.take_dropped_events(), 1);
        assert_eq!(mailbox.take_dropped_events(), 0);
    }

    #[test]
    fn graph_sync_rejects_capacity_overflow_without_partial_updates() {
        use crate::GraphComparison;
        let mut mailbox = SceneBehaviorMailbox::new(1).unwrap();
        mailbox.set_condition(1, "existing", true).unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("alert", 0, GraphComparison::Greater, 0.)
            .unwrap();
        assert!(mailbox
            .sync_graph(2, &bindings, &GraphState::default())
            .is_err());
        assert!(!mailbox.condition(2, "alert"));
        assert!(mailbox.condition(1, "existing"));
    }
}

#[cfg(test)]
mod instance_tests {
    use super::*;
    use crate::EntityBehaviorContext;

    #[test]
    fn stale_host_completion_cannot_finish_a_restarted_action() {
        let mut mailbox = SceneBehaviorMailbox::new(8).unwrap();
        mailbox.action(1, "walk", 0.);
        let old = mailbox.pending_actions().next().unwrap().2;
        mailbox.abort(1, "walk");
        mailbox.action(1, "walk", 0.);
        let new = mailbox.pending_actions().next().unwrap().2;
        assert_ne!(old, new);
        assert!(mailbox
            .finish_action_instance(1, "walk", old, BehaviorStatus::Success)
            .is_err());
        mailbox
            .finish_action_instance(1, "walk", new, BehaviorStatus::Success)
            .unwrap();
        assert_eq!(mailbox.action(1, "walk", 0.), BehaviorStatus::Success);
    }
}
