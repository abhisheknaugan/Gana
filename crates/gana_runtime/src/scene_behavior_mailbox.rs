use crate::{BehaviorStatus, EntityBehaviorContext, GraphBehaviorBindings, GraphState};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;

pub(crate) fn encode_action_name(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.as_bytes() {
        write!(&mut encoded, "{byte:02x}").unwrap();
    }
    encoded
}

pub(crate) fn decode_action_name(encoded: &str) -> Result<String, String> {
    if encoded.is_empty()
        || encoded.len() > 512
        || !encoded.len().is_multiple_of(2)
        || !encoded.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Invalid behavior name encoding".into());
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Invalid behavior name encoding")?;
    String::from_utf8(bytes).map_err(|_| "Invalid behavior name encoding".into())
}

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
    pub(crate) fn entities(&self) -> impl Iterator<Item = u64> + '_ {
        self.conditions.keys().chain(self.actions.keys()).copied()
    }

    pub(crate) fn encode_runtime_state(&self) -> String {
        let mut text = format!("gana-mailbox-state 1\nnext {}\n", self.next_generation);
        for (&entity, conditions) in &self.conditions {
            for (name, value) in conditions {
                writeln!(
                    &mut text,
                    "condition {entity} {} {}",
                    u8::from(*value),
                    encode_action_name(name)
                )
                .unwrap();
            }
        }
        for (&entity, actions) in &self.actions {
            for (name, action) in actions {
                let status = match action.status {
                    None => "running",
                    Some(BehaviorStatus::Success) => "success",
                    Some(BehaviorStatus::Failure) => "failure",
                    Some(BehaviorStatus::Running) => unreachable!(),
                };
                writeln!(
                    &mut text,
                    "action {entity} {status} {}",
                    encode_action_name(name)
                )
                .unwrap();
            }
        }
        text
    }

    /// Restore into a candidate mailbox, assigning fresh generations so stale
    /// asynchronous host completions cannot affect resumed actions.
    pub(crate) fn restore_runtime_state(&mut self, text: &str) -> Result<(), String> {
        if text.len() > 32 * 1024 * 1024 {
            return Err("Mailbox checkpoint is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-mailbox-state 1") {
            return Err("Unsupported mailbox checkpoint".into());
        }
        let saved_next: u64 = lines
            .next()
            .and_then(|s| s.strip_prefix("next "))
            .ok_or("Invalid mailbox generation")?
            .parse()
            .map_err(|_| "Invalid mailbox generation")?;
        if saved_next == 0 {
            return Err("Invalid mailbox generation".into());
        }
        let mut next = Self::new(self.capacity)?;
        next.next_generation = self.next_generation.max(saved_next);
        let mut conditions = 0;
        let mut actions = 0;
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let [kind, entity, value, name] = fields.as_slice() else {
                return Err("Invalid mailbox checkpoint entry".into());
            };
            let entity: u64 = entity.parse().map_err(|_| "Invalid mailbox entity")?;
            let name = decode_action_name(name)?;
            if !Self::valid(entity, &name) {
                return Err("Invalid mailbox checkpoint entry".into());
            }
            match *kind {
                "condition" => {
                    conditions += 1;
                    let value = match *value {
                        "0" => false,
                        "1" => true,
                        _ => return Err("Invalid mailbox condition".into()),
                    };
                    if conditions > next.capacity
                        || next
                            .conditions
                            .entry(entity)
                            .or_default()
                            .insert(name, value)
                            .is_some()
                    {
                        return Err("Duplicate or excess mailbox condition".into());
                    }
                }
                "action" => {
                    actions += 1;
                    let status = match *value {
                        "running" => None,
                        "success" => Some(BehaviorStatus::Success),
                        "failure" => Some(BehaviorStatus::Failure),
                        _ => return Err("Invalid mailbox action status".into()),
                    };
                    let generation = next.next_generation;
                    next.next_generation = generation
                        .checked_add(1)
                        .ok_or("Mailbox generation exhausted")?;
                    if actions > next.capacity
                        || next
                            .actions
                            .entry(entity)
                            .or_default()
                            .insert(name, ActionInstance { status, generation })
                            .is_some()
                    {
                        return Err("Duplicate or excess mailbox action".into());
                    }
                }
                _ => return Err("Invalid mailbox checkpoint entry".into()),
            }
        }
        // Discard obsolete queued starts, then cancel old host work before
        // announcing resumed actions. Overflow remains observable to the host.
        next.dropped = self.dropped;
        for (entity, name) in self.active_actions() {
            next.emit(BehaviorActionEvent::Cancelled {
                entity,
                name: name.into(),
            });
        }
        let resumed: Vec<_> = next
            .pending_actions()
            .map(|(entity, name, _)| (entity, name.to_owned()))
            .collect();
        for (entity, name) in resumed {
            next.emit(BehaviorActionEvent::Started { entity, name });
        }
        *self = next;
        Ok(())
    }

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
    fn mailbox_checkpoint_restores_status_and_rejects_invalid_records() {
        let mut mailbox = SceneBehaviorMailbox::new(8).unwrap();
        mailbox.set_condition(1, "visible", true).unwrap();
        mailbox.action(1, "walk", 0.);
        let generation = mailbox.pending_actions().next().unwrap().2;
        mailbox.action(2, "wait", 0.);
        mailbox
            .finish_action(2, "wait", BehaviorStatus::Failure)
            .unwrap();
        let saved = mailbox.encode_runtime_state();
        let invalid = format!("{saved}condition 1 1 {}\n", encode_action_name("visible"));
        assert!(mailbox.restore_runtime_state(&invalid).is_err());
        assert_eq!(mailbox.encode_runtime_state(), saved);
        mailbox.restore_runtime_state(&saved).unwrap();
        assert!(mailbox.condition(1, "visible"));
        assert!(mailbox
            .finish_action_instance(1, "walk", generation, BehaviorStatus::Success)
            .is_err());
        assert_eq!(mailbox.action(2, "wait", 0.), BehaviorStatus::Failure);
        let events: Vec<_> = mailbox.drain_events().collect();
        assert!(matches!(
            events.first(),
            Some(BehaviorActionEvent::Cancelled { entity: 1, .. })
        ));
        assert!(matches!(
            events.last(),
            Some(BehaviorActionEvent::Started { entity: 1, .. })
        ));
    }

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
