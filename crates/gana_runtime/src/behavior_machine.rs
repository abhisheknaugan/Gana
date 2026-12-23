use crate::{
    BehaviorCheckpoint, BehaviorContext, BehaviorDocument, BehaviorMachineDocument, BehaviorStatus,
    BehaviorTree, MachineDocumentState,
};
use std::collections::BTreeSet;

#[derive(Clone)]
pub struct BehaviorMachineState {
    pub name: String,
    pub tree: BehaviorTree,
}

/// Transitions are evaluated in authored order. The first matching guard wins.
#[derive(Clone, Debug)]
pub struct BehaviorTransition {
    pub from: usize,
    pub to: usize,
    pub condition: String,
    pub invert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BehaviorMachineStep {
    pub state: usize,
    pub transition: Option<(usize, usize)>,
    pub status: BehaviorStatus,
}

/// A state machine whose active state runs a behavior tree.
#[derive(Clone)]
pub struct BehaviorMachine {
    states: Vec<BehaviorMachineState>,
    transitions: Vec<BehaviorTransition>,
    initial: usize,
    current: usize,
}

#[derive(Clone)]
pub struct BehaviorMachineCheckpoint {
    definition: String,
    current: usize,
    tree: BehaviorCheckpoint,
}

impl BehaviorMachine {
    pub fn new(
        states: Vec<BehaviorMachineState>,
        transitions: Vec<BehaviorTransition>,
        initial: usize,
    ) -> Result<Self, String> {
        let valid_name =
            |s: &str| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
        let mut names = BTreeSet::new();
        if states.is_empty()
            || states.len() > 256
            || initial >= states.len()
            || transitions.len() > 4096
            || states.iter().any(|s| {
                !valid_name(&s.name) || !names.insert(s.name.clone()) || s.tree.status(0).is_some()
            })
            || transitions.iter().any(|t| {
                t.from >= states.len()
                    || t.to >= states.len()
                    || t.from == t.to
                    || !valid_name(&t.condition)
            })
        {
            return Err("Invalid behavior machine".into());
        }
        Ok(Self {
            states,
            transitions,
            initial,
            current: initial,
        })
    }

    pub fn current(&self) -> usize {
        self.current
    }

    /// Extract authored data without including current execution state.
    pub fn document(&self) -> Result<BehaviorMachineDocument, String> {
        let states = self
            .states
            .iter()
            .map(|s| {
                Ok(MachineDocumentState {
                    name: s.name.clone(),
                    behavior: BehaviorDocument::new(s.tree.nodes().to_vec())?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        BehaviorMachineDocument::new(states, self.transitions.clone(), self.initial)
    }

    pub fn checkpoint(&self) -> Result<BehaviorMachineCheckpoint, String> {
        Ok(BehaviorMachineCheckpoint {
            definition: self.encode()?,
            current: self.current,
            tree: self.states[self.current].tree.checkpoint()?,
        })
    }

    /// Restore the active state and its tree. Gameplay restores action effects separately.
    pub fn restore(
        &mut self,
        checkpoint: &BehaviorMachineCheckpoint,
        context: &mut impl BehaviorContext,
    ) -> Result<(), String> {
        if self.encode()? != checkpoint.definition || checkpoint.current >= self.states.len() {
            return Err("State machine checkpoint belongs to another definition".into());
        }
        self.states[self.current].tree.reset(context);
        self.states[checkpoint.current]
            .tree
            .restore(&checkpoint.tree, context)?;
        self.current = checkpoint.current;
        Ok(())
    }

    pub fn state_name(&self, index: usize) -> Option<&str> {
        self.states.get(index).map(|s| s.name.as_str())
    }

    /// At most one transition occurs per tick, before the new state runs.
    pub fn tick(
        &mut self,
        elapsed: f64,
        context: &mut impl BehaviorContext,
    ) -> Result<BehaviorMachineStep, String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid behavior delta".into());
        }
        let next = self
            .transitions
            .iter()
            .find(|t| t.from == self.current && (context.condition(&t.condition) != t.invert))
            .map(|t| t.to);
        let transition = next.map(|to| {
            let from = self.current;
            self.states[from].tree.reset(context);
            self.current = to;
            (from, to)
        });
        let status = self.states[self.current].tree.tick(elapsed, context)?;
        Ok(BehaviorMachineStep {
            state: self.current,
            transition,
            status,
        })
    }

    pub fn reset(&mut self, context: &mut impl BehaviorContext) {
        self.states[self.current].tree.reset(context);
        self.current = self.initial;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BehaviorNode;

    #[derive(Default)]
    struct Context {
        alert: bool,
        aborted: Vec<String>,
    }
    impl BehaviorContext for Context {
        fn condition(&mut self, _: &str) -> bool {
            self.alert
        }
        fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
            BehaviorStatus::Running
        }
        fn abort(&mut self, name: &str) {
            self.aborted.push(name.into());
        }
    }

    #[test]
    fn transitions_cancel_old_state_and_run_only_one_transition_per_tick() {
        let states = ["patrol", "investigate"]
            .into_iter()
            .map(|name| BehaviorMachineState {
                name: name.into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action(name.into())]).unwrap(),
            })
            .collect();
        let transitions = vec![
            BehaviorTransition {
                from: 0,
                to: 1,
                condition: "alert".into(),
                invert: false,
            },
            BehaviorTransition {
                from: 1,
                to: 0,
                condition: "alert".into(),
                invert: true,
            },
        ];
        let mut machine = BehaviorMachine::new(states, transitions, 0).unwrap();
        let mut ctx = Context::default();
        assert_eq!(machine.tick(0.1, &mut ctx).unwrap().transition, None);
        ctx.alert = true;
        assert_eq!(
            machine.tick(0.1, &mut ctx).unwrap().transition,
            Some((0, 1))
        );
        assert_eq!(ctx.aborted, ["patrol"]);
        ctx.alert = false;
        assert_eq!(
            machine.tick(0.1, &mut ctx).unwrap().transition,
            Some((1, 0))
        );
        assert_eq!(ctx.aborted, ["patrol", "investigate"]);
        machine.reset(&mut ctx);
        assert_eq!(ctx.aborted, ["patrol", "investigate", "patrol"]);
    }

    #[test]
    fn machine_checkpoint_restores_active_state() {
        let states = ["patrol", "investigate"]
            .into_iter()
            .map(|name| BehaviorMachineState {
                name: name.into(),
                tree: BehaviorTree::new(vec![BehaviorNode::Action(name.into())]).unwrap(),
            })
            .collect();
        let transitions = vec![BehaviorTransition {
            from: 0,
            to: 1,
            condition: "alert".into(),
            invert: false,
        }];
        let mut machine = BehaviorMachine::new(states, transitions, 0).unwrap();
        let mut ctx = Context::default();
        machine.tick(0.1, &mut ctx).unwrap();
        let checkpoint = machine.checkpoint().unwrap();
        ctx.alert = true;
        machine.tick(0.1, &mut ctx).unwrap();
        machine.restore(&checkpoint, &mut ctx).unwrap();
        assert_eq!(machine.current(), 0);
        assert_eq!(ctx.aborted, ["patrol", "investigate"]);
    }
}
#[path = "behavior_machine_checkpoint.rs"]
mod machine_checkpoint;
#[path = "behavior_machine_io.rs"]
mod machine_io;
