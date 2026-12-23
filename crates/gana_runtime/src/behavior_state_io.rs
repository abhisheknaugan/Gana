use super::{BehaviorCheckpoint, BehaviorNode, BehaviorStatus, BehaviorTree, State};

const HEADER: &str = "gana-behavior-checkpoint 1";
const SEPARATOR: &str = "\n--- state ---\n";
const MAX_BYTES: usize = 2 * 1024 * 1024;

impl BehaviorCheckpoint {
    pub fn encode(&self) -> String {
        let mut out = format!("{HEADER}\n{}--- state ---\n", self.definition);
        for state in &self.states {
            let status = match state.last {
                None => "none",
                Some(BehaviorStatus::Running) => "running",
                Some(BehaviorStatus::Success) => "success",
                Some(BehaviorStatus::Failure) => "failure",
            };
            out.push_str(&format!(
                "{status} {} {} {} {:?}\n",
                u8::from(state.active),
                state.cursor,
                state.repeats,
                state.waited
            ));
        }
        out
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Behavior checkpoint is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let text = normalized.as_str();
        let (header, body) = text.split_once('\n').ok_or("Invalid behavior checkpoint")?;
        if header != HEADER {
            return Err("Unsupported behavior checkpoint".into());
        }
        let (definition, records) = body.split_once(SEPARATOR).ok_or("Missing behavior state")?;
        let tree = BehaviorTree::decode(definition)?;
        let invalid = || "Invalid behavior state".to_string();
        let mut states = Vec::with_capacity(tree.nodes.len());
        for (node, line) in tree.nodes.iter().zip(records.lines()) {
            let fields: Vec<_> = line.split_whitespace().collect();
            let [status, active, cursor, repeats, waited] = fields.as_slice() else {
                return Err(invalid());
            };
            let last = match *status {
                "none" => None,
                "running" => Some(BehaviorStatus::Running),
                "success" => Some(BehaviorStatus::Success),
                "failure" => Some(BehaviorStatus::Failure),
                _ => return Err(invalid()),
            };
            let active = match *active {
                "0" => false,
                "1" => true,
                _ => return Err(invalid()),
            };
            let cursor: usize = cursor.parse().map_err(|_| invalid())?;
            let repeats: u32 = repeats.parse().map_err(|_| invalid())?;
            let waited: f64 = waited.parse().map_err(|_| invalid())?;
            let valid_cursor = match node {
                BehaviorNode::Sequence(c) | BehaviorNode::Selector(c) => {
                    cursor <= c.len() && (last != Some(BehaviorStatus::Running) || cursor < c.len())
                }
                BehaviorNode::ReactiveSelector(c) | BehaviorNode::ReactiveSequence(c) => {
                    cursor < c.len()
                }
                _ => cursor == 0,
            };
            let valid_repeats = match node {
                BehaviorNode::Repeat { count, .. } => repeats <= *count,
                _ => repeats == 0,
            };
            let valid_wait = match node {
                BehaviorNode::Wait(duration) => {
                    waited.is_finite() && waited >= 0. && waited <= *duration
                }
                _ => waited == 0.,
            };
            if !valid_cursor
                || !valid_repeats
                || !valid_wait
                || active
                    != (matches!(node, BehaviorNode::Action(_))
                        && last == Some(BehaviorStatus::Running))
            {
                return Err(invalid());
            }
            states.push(State {
                cursor,
                repeats,
                waited,
                active,
                last,
            });
        }
        if states.len() != tree.nodes.len() || records.lines().count() != states.len() {
            return Err("Behavior state count mismatch".into());
        }
        Ok(Self {
            definition: tree.encode()?,
            states,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BehaviorContext;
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
    fn checkpoint_documents_round_trip_and_reject_invalid_state() {
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::Sequence(vec![1, 2]),
            BehaviorNode::Wait(1.),
            BehaviorNode::Action("walk".into()),
        ])
        .unwrap();
        tree.tick(0.25, &mut Context).unwrap();
        let text = tree.checkpoint().unwrap().encode();
        let decoded = BehaviorCheckpoint::decode(&text).unwrap();
        assert_eq!(decoded.encode(), text);
        assert!(BehaviorCheckpoint::decode(&text.replace('\n', "\r\n")).is_ok());
        tree.tick(0.75, &mut Context).unwrap();
        tree.restore(&decoded, &mut Context).unwrap();
        assert_eq!(tree.debug_nodes()[1].waited, 0.25);
        assert!(BehaviorCheckpoint::decode(&text.replace("0.25", "NaN")).is_err());
        assert!(BehaviorCheckpoint::decode(&(text + "none 0 0 0 0\n")).is_err());
        let mut action = BehaviorTree::new(vec![BehaviorNode::Action("walk".into())]).unwrap();
        action.tick(0.1, &mut Context).unwrap();
        let active = action.checkpoint().unwrap().encode();
        assert!(BehaviorCheckpoint::decode(&active.replace("running 1", "running 0")).is_err());
    }
}
