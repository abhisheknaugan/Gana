use crate::{BehaviorStatus, SceneBehaviorMailbox};
use std::{collections::BTreeMap, fmt::Write};

/// Explicitly configured actions that succeed after a fixed amount of simulation time.
#[derive(Clone, Default)]
pub struct TimedBehaviorActions {
    durations: BTreeMap<String, f64>,
    elapsed: BTreeMap<(u64, String, u64), f64>,
}

impl TimedBehaviorActions {
    pub(crate) fn encode_running(&self, mailbox: &SceneBehaviorMailbox) -> String {
        let mut text = String::from("gana-timed-running 1\n");
        for (entity, name, generation) in mailbox.pending_actions() {
            if let Some(elapsed) = self.elapsed.get(&(entity, name.to_owned(), generation)) {
                writeln!(
                    &mut text,
                    "timer {entity} {:016x} {}",
                    elapsed.to_bits(),
                    crate::scene_behavior_mailbox::encode_action_name(name)
                )
                .unwrap();
            }
        }
        text
    }

    pub(crate) fn restore_running(
        &mut self,
        text: &str,
        mailbox: &SceneBehaviorMailbox,
    ) -> Result<(), String> {
        if text.len() > 32 * 1024 * 1024 {
            return Err("Timed action checkpoint is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-timed-running 1") {
            return Err("Unsupported timed action checkpoint".into());
        }
        let pending: BTreeMap<_, _> = mailbox
            .pending_actions()
            .map(|(entity, name, generation)| ((entity, name.to_owned()), generation))
            .collect();
        let mut elapsed = BTreeMap::new();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["timer", entity, bits, name] = fields.as_slice() else {
                return Err("Invalid timed action checkpoint".into());
            };
            let entity: u64 = entity.parse().map_err(|_| "Invalid timer entity")?;
            let name = crate::scene_behavior_mailbox::decode_action_name(name)?;
            if bits.len() != 16 {
                return Err("Invalid timer value".into());
            }
            let bits = u64::from_str_radix(bits, 16).map_err(|_| "Invalid timer value")?;
            let value = f64::from_bits(bits);
            let duration = self.durations.get(&name).ok_or("Unknown timed action")?;
            let generation = *pending
                .get(&(entity, name.clone()))
                .ok_or("Timer has no pending action")?;
            if !value.is_finite()
                || value < 0.
                || value >= *duration
                || elapsed.insert((entity, name, generation), value).is_some()
            {
                return Err("Invalid or duplicate timer".into());
            }
        }
        self.elapsed = elapsed;
        Ok(())
    }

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

    /// Persist authored durations only, excluding running timers.
    pub fn encode(&self) -> String {
        let mut text = String::from("gana-timed-actions 1\n");
        for (name, seconds) in &self.durations {
            write!(&mut text, "action {:016x} ", seconds.to_bits()).unwrap();
            for byte in name.as_bytes() {
                write!(&mut text, "{byte:02x}").unwrap();
            }
            text.push('\n');
        }
        text
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > 3 * 1024 * 1024 {
            return Err("Timed action document is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-timed-actions 1") {
            return Err("Unsupported timed action document".into());
        }
        let mut actions = Self::default();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["action", bits, name] = fields.as_slice() else {
                return Err("Invalid timed action entry".into());
            };
            if bits.len() != 16 || name.len() > 512 || name.len() % 2 != 0 || !name.is_ascii() {
                return Err("Invalid timed action encoding".into());
            }
            let bits =
                u64::from_str_radix(bits, 16).map_err(|_| "Invalid timed action duration")?;
            let bytes = (0..name.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&name[i..i + 2], 16))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid timed action name")?;
            let name = String::from_utf8(bytes).map_err(|_| "Invalid timed action name")?;
            if actions.durations.contains_key(&name) {
                return Err("Duplicate timed action".into());
            }
            actions.set_duration(&name, f64::from_bits(bits))?;
        }
        Ok(actions)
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

#[cfg(test)]
mod codec_tests {
    use super::*;

    #[test]
    fn timed_action_codec_preserves_durations_without_running_state() {
        let mut actions = TimedBehaviorActions::default();
        actions.set_duration("待機", 0.125).unwrap();
        let encoded = actions.encode();
        assert_eq!(
            TimedBehaviorActions::decode(&encoded).unwrap().encode(),
            encoded
        );
        let duplicate = format!("{encoded}{}\n", encoded.lines().nth(1).unwrap());
        assert!(TimedBehaviorActions::decode(&duplicate).is_err());
        assert!(
            TimedBehaviorActions::decode("gana-timed-actions 1\naction 7ff8000000000000 61\n")
                .is_err()
        );
    }
}
