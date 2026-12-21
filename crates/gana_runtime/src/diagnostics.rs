//! Bounded, local structured diagnostics for runtime and editor tools.
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Debug,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub sequence: u64,
    pub severity: Severity,
    pub subsystem: String,
    pub message: String,
    pub fields: BTreeMap<String, String>,
}

struct State {
    next: u64,
    entries: VecDeque<Diagnostic>,
}

#[derive(Clone)]
pub struct DiagnosticLog {
    capacity: usize,
    state: Arc<Mutex<State>>,
}

impl DiagnosticLog {
    pub fn new(capacity: usize) -> Result<Self, String> {
        if !(1..=100_000).contains(&capacity) {
            return Err("Invalid diagnostic capacity".into());
        }
        Ok(Self {
            capacity,
            state: Arc::new(Mutex::new(State {
                next: 0,
                entries: VecDeque::new(),
            })),
        })
    }

    pub fn record(
        &self,
        severity: Severity,
        subsystem: &str,
        message: &str,
        fields: BTreeMap<String, String>,
    ) -> Result<u64, String> {
        if subsystem.is_empty()
            || subsystem.len() > 128
            || message.len() > 8192
            || fields.len() > 32
            || fields
                .iter()
                .any(|(k, v)| k.is_empty() || k.len() > 128 || v.len() > 2048)
        {
            return Err("Invalid diagnostic entry".into());
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let sequence = state.next;
        state.next = sequence
            .checked_add(1)
            .ok_or("Diagnostic sequence overflow")?;
        if state.entries.len() == self.capacity {
            state.entries.pop_front();
        }
        state.entries.push_back(Diagnostic {
            sequence,
            severity,
            subsystem: subsystem.into(),
            message: message.into(),
            fields,
        });
        Ok(sequence)
    }

    /// Return retained entries in sequence order, optionally after a previous sequence.
    pub fn snapshot(&self, minimum: Severity, after: Option<u64>) -> Vec<Diagnostic> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .iter()
            .filter(|e| e.severity >= minimum && after.is_none_or(|n| e.sequence > n))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_log_filters_and_shares_sequence() {
        let log = DiagnosticLog::new(2).unwrap();
        log.record(Severity::Debug, "test", "first", BTreeMap::new())
            .unwrap();
        let other = log.clone();
        std::thread::spawn(move || {
            other
                .record(Severity::Warning, "test", "second", BTreeMap::new())
                .unwrap()
        })
        .join()
        .unwrap();
        log.record(Severity::Error, "test", "third", BTreeMap::new())
            .unwrap();
        let entries = log.snapshot(Severity::Warning, Some(1));
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (entries[0].sequence, entries[0].message.as_str()),
            (2, "third")
        );
        assert_eq!(log.snapshot(Severity::Debug, None).len(), 2);
        assert!(log
            .record(Severity::Info, "", "invalid", BTreeMap::new())
            .is_err());
    }
}
