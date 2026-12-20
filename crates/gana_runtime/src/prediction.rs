use std::collections::VecDeque;

#[derive(Clone, Debug)]
struct InputFrame<I> {
    sequence: u64,
    input: I,
}

/// Replays unacknowledged local inputs from the latest authoritative state.
pub struct PredictionBuffer<S, I> {
    state: S,
    pending: VecDeque<InputFrame<I>>,
    next: u64,
    acknowledged: u64,
    capacity: usize,
}
impl<S: Clone, I> PredictionBuffer<S, I> {
    pub fn new(state: S, capacity: usize) -> Result<Self, String> {
        if !(1..=4096).contains(&capacity) {
            return Err("Invalid prediction capacity".into());
        }
        Ok(Self {
            state,
            pending: VecDeque::new(),
            next: 1,
            acknowledged: 0,
            capacity,
        })
    }
    pub fn state(&self) -> &S {
        &self.state
    }
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
    /// The same deterministic simulation step must be used by the authority.
    pub fn predict(
        &mut self,
        input: I,
        step: impl FnOnce(&S, &I) -> Result<S, String>,
    ) -> Result<u64, String> {
        if self.pending.len() >= self.capacity {
            return Err("Prediction history full".into());
        }
        let next = self.next.checked_add(1).ok_or("Input sequence exhausted")?;
        let state = step(&self.state, &input)?;
        let sequence = self.next;
        self.next = next;
        self.state = state;
        self.pending.push_back(InputFrame { sequence, input });
        Ok(sequence)
    }
    /// Reject stale acknowledgements. A failed replay leaves the buffer unchanged.
    pub fn reconcile(
        &mut self,
        acknowledged: u64,
        authoritative: S,
        mut step: impl FnMut(&S, &I) -> Result<S, String>,
    ) -> Result<usize, String> {
        if acknowledged < self.acknowledged || acknowledged >= self.next {
            return Err("Invalid input acknowledgement".into());
        }
        let mut state = authoritative;
        let mut replayed = 0;
        for frame in self.pending.iter().filter(|f| f.sequence > acknowledged) {
            state = step(&state, &frame.input)?;
            replayed += 1;
        }
        self.pending.retain(|f| f.sequence > acknowledged);
        self.acknowledged = acknowledged;
        self.state = state;
        Ok(replayed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconciliation_replays_only_unacknowledged_inputs() {
        let step = |s: &i32, i: &i32| Ok(s + i);
        let mut p = PredictionBuffer::new(0, 4).unwrap();
        assert_eq!(p.predict(1, step).unwrap(), 1);
        p.predict(2, step).unwrap();
        p.predict(3, step).unwrap();
        assert_eq!(*p.state(), 6);
        assert_eq!(p.reconcile(1, 10, step).unwrap(), 2);
        assert_eq!(*p.state(), 15);
        assert!(p.reconcile(0, 0, step).is_err());
        assert!(p.reconcile(2, 0, |_, _| Err("step failed".into())).is_err());
        assert_eq!(*p.state(), 15);
        assert_eq!(p.pending(), 2);
    }
}
