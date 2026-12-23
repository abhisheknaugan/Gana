use crate::{BehaviorStatus, SceneBehaviorMailbox};
use std::collections::BTreeMap;

/// Explicitly configured actions that succeed after a fixed amount of simulation time.
#[derive(Clone, Default)]
pub struct TimedBehaviorActions {
    durations: BTreeMap<String, f64>,
    elapsed: BTreeMap<(u64, String, u64), f64>,
}

impl TimedBehaviorActions {
    pub fn set_duration(&mut self, name: &str, seconds: f64) -> Result<(), String> {
        if name.trim().is_empty()
            || name.len() > 256
            || name.chars().any(char::is_control)
            || !seconds.is_finite()
            || !(0.0..=86400.0).contains(&seconds)
            || (self.durations.len() >= 4096 && !self.durations.contains_key(name))
        {
            return Err("Invalid timed behavior action".into());
        }
        self.durations.insert(name.into(), seconds);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.elapsed.retain(|(_, action, _), _| action != name);
        self.durations.remove(name).is_some()
    }

    pub fn durations(&self) -> &BTreeMap<String, f64> {
        &self.durations
    }

    /// Advance pending configured actions. Other actions remain available to the host.
    pub fn advance(
        &mut self,
        mailbox: &mut SceneBehaviorMailbox,
        seconds: f64,
    ) -> Result<(), String> {
        if !seconds.is_finite() || !(0.0..=3600.0).contains(&seconds) {
            return Err("Invalid timed action step".into());
        }
        let pending: Vec<_> = mailbox
            .pending_actions()
            .map(|(entity, name, generation)| (entity, name.to_owned(), generation))
            .collect();
        let active: std::collections::BTreeSet<_> = pending.iter().cloned().collect();
        self.elapsed.retain(|key, _| active.contains(key));
        for (entity, name, generation) in pending {
            let Some(&duration) = self.durations.get(&name) else {
                continue;
            };
            let elapsed = self
                .elapsed
                .entry((entity, name.clone(), generation))
                .or_default();
            *elapsed = (*elapsed + seconds).min(duration);
            if *elapsed >= duration {
                mailbox.finish_action(entity, &name, BehaviorStatus::Success)?;
                self.elapsed.remove(&(entity, name, generation));
            }
        }
        Ok(())
    }

    pub fn clear_running(&mut self) {
        self.elapsed.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BehaviorStatus, EntityBehaviorContext};

    #[test]
    fn timed_actions_restart_on_new_instances_and_leave_other_actions_alone() {
        let mut mailbox = SceneBehaviorMailbox::new(16).unwrap();
        let mut actions = TimedBehaviorActions::default();
        actions.set_duration("wait", 1.).unwrap();
        assert!(actions.set_duration("bad", f64::NAN).is_err());
        mailbox.action(1, "wait", 0.);
        mailbox.action(2, "walk", 0.);
        actions.advance(&mut mailbox, 0.75).unwrap();
        mailbox.abort(1, "wait");
        mailbox.action(1, "wait", 0.);
        actions.advance(&mut mailbox, 0.5).unwrap();
        assert_eq!(mailbox.pending_actions().count(), 2);
        assert!(actions.advance(&mut mailbox, f64::INFINITY).is_err());
        actions.advance(&mut mailbox, 0.5).unwrap();
        assert_eq!(mailbox.action(1, "wait", 0.), BehaviorStatus::Success);
        assert_eq!(mailbox.action(2, "walk", 0.), BehaviorStatus::Running);
    }
}
