use super::{BehaviorMachine, BehaviorMachineState, BehaviorTransition};
use crate::BehaviorTree;
use std::fmt::Write;

const HEADER: &str = "gana-state-machine 1";
const MAX_BYTES: usize = 8 * 1024 * 1024;

impl BehaviorMachine {
    /// Encode authored states and transitions. Execution starts at the initial state on load.
    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!(
            "{HEADER}\ninitial {}\nstates {}\n",
            self.initial,
            self.states.len()
        );
        for state in &self.states {
            let tree = state.tree.encode()?;
            writeln!(&mut out, "state {} {}", state.name.len(), tree.len())
                .map_err(|e| e.to_string())?;
            out.push_str(&state.name);
            out.push_str(&tree);
            if out.len() > MAX_BYTES {
                return Err("State machine file is too large".into());
            }
        }
        writeln!(&mut out, "transitions {}", self.transitions.len()).map_err(|e| e.to_string())?;
        for t in &self.transitions {
            writeln!(
                &mut out,
                "transition {} {} {} {}",
                t.from,
                t.to,
                u8::from(t.invert),
                t.condition.len()
            )
            .map_err(|e| e.to_string())?;
            out.push_str(&t.condition);
            out.push('\n');
        }
        if out.len() > MAX_BYTES {
            return Err("State machine file is too large".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        let invalid = || "Invalid state machine document".to_string();
        if text.len() > MAX_BYTES {
            return Err("State machine file is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let mut text = normalized.as_str();
        fn line<'a>(text: &mut &'a str) -> Result<&'a str, String> {
            let (head, tail) = text
                .split_once('\n')
                .ok_or("Incomplete state machine document")?;
            *text = tail;
            Ok(head)
        }
        fn take<'a>(text: &mut &'a str, size: usize) -> Result<&'a str, String> {
            if !text.is_char_boundary(size) {
                return Err("Invalid state machine length".into());
            }
            let (head, tail) = text.split_at(size);
            *text = tail;
            Ok(head)
        }
        fn number(s: &str) -> Result<usize, String> {
            s.parse().map_err(|_| "Invalid state machine number".into())
        }
        if line(&mut text)? != HEADER {
            return Err("Unsupported state machine format".into());
        }
        let initial = line(&mut text)?
            .strip_prefix("initial ")
            .ok_or_else(invalid)
            .and_then(number)?;
        let count = line(&mut text)?
            .strip_prefix("states ")
            .ok_or_else(invalid)
            .and_then(number)?;
        if count == 0 || count > 256 {
            return Err(invalid());
        }
        let mut states = Vec::with_capacity(count);
        for _ in 0..count {
            let fields: Vec<_> = line(&mut text)?.split_whitespace().collect();
            let ["state", name_len, tree_len] = fields.as_slice() else {
                return Err(invalid());
            };
            let name = take(&mut text, number(name_len)?)?.to_string();
            let tree = BehaviorTree::decode(take(&mut text, number(tree_len)?)?)?;
            states.push(BehaviorMachineState { name, tree });
        }
        let count = line(&mut text)?
            .strip_prefix("transitions ")
            .ok_or_else(invalid)
            .and_then(number)?;
        if count > 4096 {
            return Err(invalid());
        }
        let mut transitions = Vec::with_capacity(count);
        for _ in 0..count {
            let fields: Vec<_> = line(&mut text)?.split_whitespace().collect();
            let ["transition", from, to, invert, size] = fields.as_slice() else {
                return Err(invalid());
            };
            let invert = match *invert {
                "0" => false,
                "1" => true,
                _ => return Err(invalid()),
            };
            let condition = take(&mut text, number(size)?)?.to_string();
            if !line(&mut text)?.is_empty() {
                return Err(invalid());
            }
            transitions.push(BehaviorTransition {
                from: number(from)?,
                to: number(to)?,
                invert,
                condition,
            });
        }
        if !text.is_empty() {
            return Err(invalid());
        }
        Self::new(states, transitions, initial)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BehaviorNode;

    #[test]
    fn machine_documents_preserve_unicode_and_validate_lengths() {
        let states = vec![
            BehaviorMachineState {
                name: "Patrol".into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
            },
            BehaviorMachineState {
                name: "खोज".into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action("investigate".into())]).unwrap(),
            },
        ];
        let machine = BehaviorMachine::new(
            states,
            vec![BehaviorTransition {
                from: 0,
                to: 1,
                condition: "Target visible".into(),
                invert: false,
            }],
            0,
        )
        .unwrap();
        let encoded = machine.encode().unwrap();
        assert_eq!(
            BehaviorMachine::decode(&encoded).unwrap().encode().unwrap(),
            encoded
        );
        assert!(BehaviorMachine::decode(&encoded.replace('\n', "\r\n")).is_ok());
        assert!(BehaviorMachine::decode(&encoded.replace("state 6 ", "state 999999999 ")).is_err());
        assert!(BehaviorMachine::decode(&(encoded + "extra")).is_err());
    }
}
