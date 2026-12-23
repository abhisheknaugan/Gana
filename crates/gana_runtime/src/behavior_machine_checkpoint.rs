use super::{BehaviorMachine, BehaviorMachineCheckpoint};
use crate::BehaviorCheckpoint;

const HEADER: &str = "gana-machine-checkpoint 1";
const MAX_BYTES: usize = 12 * 1024 * 1024;

impl BehaviorMachineCheckpoint {
    pub fn encode(&self) -> String {
        let tree = self.tree.encode();
        format!(
            "{HEADER}\ncurrent {}\nmachine {}\n{}tree {}\n{}",
            self.current,
            self.definition.len(),
            self.definition,
            tree.len(),
            tree
        )
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Machine checkpoint is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let mut text = normalized.as_str();
        let invalid = || "Invalid machine checkpoint".to_string();
        fn line<'a>(text: &mut &'a str) -> Result<&'a str, String> {
            let (head, tail) = text
                .split_once('\n')
                .ok_or("Incomplete machine checkpoint")?;
            *text = tail;
            Ok(head)
        }
        fn take<'a>(text: &mut &'a str, len: usize) -> Result<&'a str, String> {
            if !text.is_char_boundary(len) {
                return Err("Invalid checkpoint length".into());
            }
            let (head, tail) = text.split_at(len);
            *text = tail;
            Ok(head)
        }
        if line(&mut text)? != HEADER {
            return Err("Unsupported machine checkpoint".into());
        }
        let number = |s: &str| s.parse::<usize>().map_err(|_| invalid());
        let current = number(
            line(&mut text)?
                .strip_prefix("current ")
                .ok_or_else(invalid)?,
        )?;
        let machine_len = number(
            line(&mut text)?
                .strip_prefix("machine ")
                .ok_or_else(invalid)?,
        )?;
        let machine = BehaviorMachine::decode(take(&mut text, machine_len)?)?;
        if current >= machine.states.len() {
            return Err(invalid());
        }
        let tree_len = number(line(&mut text)?.strip_prefix("tree ").ok_or_else(invalid)?)?;
        let tree = BehaviorCheckpoint::decode(take(&mut text, tree_len)?)?;
        if !text.is_empty() || tree.definition() != machine.states[current].tree.encode()? {
            return Err("Machine checkpoint tree does not match active state".into());
        }
        Ok(Self {
            definition: machine.encode()?,
            current,
            tree,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorContext, BehaviorMachineState, BehaviorNode, BehaviorStatus, BehaviorTransition,
        BehaviorTree,
    };

    struct Context(bool);
    impl BehaviorContext for Context {
        fn condition(&mut self, _: &str) -> bool {
            self.0
        }
        fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
            BehaviorStatus::Running
        }
    }

    #[test]
    fn machine_checkpoint_documents_restore_and_validate_active_tree() {
        let states = ["idle", "alert"]
            .into_iter()
            .map(|name| BehaviorMachineState {
                name: name.into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action(name.into())]).unwrap(),
            })
            .collect();
        let mut machine = BehaviorMachine::new(
            states,
            vec![BehaviorTransition {
                from: 0,
                to: 1,
                condition: "seen".into(),
                invert: false,
            }],
            0,
        )
        .unwrap();
        let mut context = Context(true);
        machine.tick(0.1, &mut context).unwrap();
        let encoded = machine.checkpoint().unwrap().encode();
        let checkpoint = BehaviorMachineCheckpoint::decode(&encoded).unwrap();
        assert!(
            BehaviorMachineCheckpoint::decode(&encoded.replace("current 1", "current 0")).is_err()
        );
        assert!(BehaviorMachineCheckpoint::decode(&encoded.replace('\n', "\r\n")).is_ok());
        machine.reset(&mut context);
        machine.restore(&checkpoint, &mut context).unwrap();
        assert_eq!(machine.current(), 1);
    }
}
