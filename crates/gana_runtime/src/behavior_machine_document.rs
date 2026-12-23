use crate::{BehaviorDocument, BehaviorMachine, BehaviorMachineState, BehaviorTransition};

#[derive(Clone)]
pub struct MachineDocumentState {
    pub name: String,
    pub behavior: BehaviorDocument,
}

/// Editable state machine data. Every edit is validated before it is committed.
#[derive(Clone)]
pub struct BehaviorMachineDocument {
    states: Vec<MachineDocumentState>,
    transitions: Vec<BehaviorTransition>,
    initial: usize,
}

impl BehaviorMachineDocument {
    pub fn new(
        states: Vec<MachineDocumentState>,
        transitions: Vec<BehaviorTransition>,
        initial: usize,
    ) -> Result<Self, String> {
        let doc = Self {
            states,
            transitions,
            initial,
        };
        doc.validate()?;
        Ok(doc)
    }

    fn validate(&self) -> Result<(), String> {
        self.build()?.encode()?;
        Ok(())
    }

    pub fn build(&self) -> Result<BehaviorMachine, String> {
        let states = self
            .states
            .iter()
            .map(|s| {
                Ok(BehaviorMachineState {
                    name: s.name.clone(),
                    tree: s.behavior.build()?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        BehaviorMachine::new(states, self.transitions.clone(), self.initial)
    }

    pub fn encode(&self) -> Result<String, String> {
        self.build()?.encode()
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        BehaviorMachine::decode(text)?.document()
    }

    pub fn states(&self) -> &[MachineDocumentState] {
        &self.states
    }
    pub fn transitions(&self) -> &[BehaviorTransition] {
        &self.transitions
    }
    pub fn initial(&self) -> usize {
        self.initial
    }

    fn commit(&mut self, candidate: Self) -> Result<(), String> {
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    pub fn add_state(&mut self, state: MachineDocumentState) -> Result<usize, String> {
        let mut next = self.clone();
        let index = next.states.len();
        next.states.push(state);
        self.commit(next)?;
        Ok(index)
    }

    pub fn replace_state(
        &mut self,
        index: usize,
        state: MachineDocumentState,
    ) -> Result<(), String> {
        let mut next = self.clone();
        *next.states.get_mut(index).ok_or("Unknown state")? = state;
        self.commit(next)
    }

    pub fn set_initial(&mut self, index: usize) -> Result<(), String> {
        let mut next = self.clone();
        next.initial = index;
        self.commit(next)
    }

    /// Remove incident transitions and remap remaining state indices.
    pub fn remove_state(&mut self, index: usize) -> Result<(), String> {
        if index >= self.states.len() || index == self.initial {
            return Err("Choose a different initial state before removal".into());
        }
        let mut next = self.clone();
        next.states.remove(index);
        if next.initial > index {
            next.initial -= 1;
        }
        next.transitions
            .retain(|t| t.from != index && t.to != index);
        for t in &mut next.transitions {
            if t.from > index {
                t.from -= 1;
            }
            if t.to > index {
                t.to -= 1;
            }
        }
        self.commit(next)
    }

    pub fn insert_transition(
        &mut self,
        position: usize,
        transition: BehaviorTransition,
    ) -> Result<(), String> {
        if position > self.transitions.len() {
            return Err("Invalid transition position".into());
        }
        let mut next = self.clone();
        next.transitions.insert(position, transition);
        self.commit(next)
    }

    pub fn remove_transition(&mut self, position: usize) -> Result<(), String> {
        if position >= self.transitions.len() {
            return Err("Invalid transition position".into());
        }
        let mut next = self.clone();
        next.transitions.remove(position);
        self.commit(next)
    }

    pub fn move_transition(&mut self, from: usize, to: usize) -> Result<(), String> {
        if from >= self.transitions.len() || to >= self.transitions.len() {
            return Err("Invalid transition position".into());
        }
        let mut next = self.clone();
        let transition = next.transitions.remove(from);
        next.transitions.insert(to, transition);
        self.commit(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BehaviorNode;

    fn state(name: &str) -> MachineDocumentState {
        MachineDocumentState {
            name: name.into(),
            behavior: BehaviorDocument::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
        }
    }

    #[test]
    fn machine_edits_remap_transitions_and_reject_invalid_changes() {
        let transition = |from, to| BehaviorTransition {
            from,
            to,
            condition: "ready".into(),
            invert: false,
        };
        let mut doc = BehaviorMachineDocument::new(
            vec![state("idle"), state("walk"), state("run")],
            vec![transition(0, 1), transition(0, 2), transition(2, 1)],
            0,
        )
        .unwrap();
        assert!(doc.remove_state(0).is_err());
        assert!(doc.add_state(state("idle")).is_err());
        assert!(doc.insert_transition(0, transition(0, 99)).is_err());
        doc.remove_state(1).unwrap();
        assert_eq!(doc.states().len(), 2);
        assert_eq!(doc.transitions().len(), 1);
        assert_eq!((doc.transitions()[0].from, doc.transitions()[0].to), (0, 1));
        doc.insert_transition(1, transition(1, 0)).unwrap();
        doc.move_transition(1, 0).unwrap();
        assert_eq!(doc.transitions()[0].from, 1);
        doc.remove_transition(0).unwrap();
        doc.set_initial(1).unwrap();
        doc.remove_state(0).unwrap();
        assert_eq!(doc.initial(), 0);
        assert!(doc.build().is_ok());
    }

    #[test]
    fn authored_machine_round_trip_excludes_runtime_state() {
        let mut doc =
            BehaviorMachineDocument::new(vec![state("idle"), state("walk")], vec![], 0).unwrap();
        doc.set_initial(1).unwrap();
        let encoded = doc.encode().unwrap();
        let restored = BehaviorMachineDocument::decode(&encoded).unwrap();
        assert_eq!(restored.initial(), 1);
        assert_eq!(restored.encode().unwrap(), encoded);
    }
}
