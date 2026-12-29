/// Policy for the decoded resident-cell budget, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldMemoryPolicy {
    pub min_bytes: u64,
    pub max_bytes: u64,
    /// System memory headroom to leave for the rest of the application.
    pub reserve_bytes: u64,
    /// Maximum budget increase per recovery step.
    pub recovery_step_bytes: u64,
    /// Consecutive samples above the current budget before increasing it.
    pub recovery_samples: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldMemoryDecision {
    pub budget_bytes: u64,
    pub target_bytes: u64,
    pub below_reserve: bool,
    pub changed: bool,
}

/// Hysteretic budget controller. The caller supplies system memory samples.
pub struct WorldMemoryGovernor {
    policy: WorldMemoryPolicy,
    budget: u64,
    recovery: u32,
}

impl WorldMemoryGovernor {
    pub fn new(policy: WorldMemoryPolicy) -> Result<Self, String> {
        if policy.min_bytes == 0
            || policy.max_bytes < policy.min_bytes
            || policy.recovery_step_bytes == 0
            || policy.recovery_samples == 0
        {
            return Err("Invalid world memory policy".into());
        }
        Ok(Self {
            budget: policy.max_bytes,
            policy,
            recovery: 0,
        })
    }

    /// Available bytes must exclude memory already resident. Budget reductions
    /// happen immediately, while recovery requires consecutive samples.
    pub fn sample(&mut self, resident_bytes: u64, available_bytes: u64) -> WorldMemoryDecision {
        let target = if available_bytes >= self.policy.reserve_bytes {
            resident_bytes.saturating_add(available_bytes - self.policy.reserve_bytes)
        } else {
            resident_bytes.saturating_sub(self.policy.reserve_bytes - available_bytes)
        }
        .clamp(self.policy.min_bytes, self.policy.max_bytes);
        let previous = self.budget;
        if target < self.budget {
            self.budget = target;
            self.recovery = 0;
        } else if target > self.budget {
            self.recovery = self.recovery.saturating_add(1);
            if self.recovery >= self.policy.recovery_samples {
                self.budget = self
                    .budget
                    .saturating_add(self.policy.recovery_step_bytes)
                    .min(target);
                self.recovery = 0;
            }
        } else {
            self.recovery = 0;
        }
        WorldMemoryDecision {
            budget_bytes: self.budget,
            target_bytes: target,
            below_reserve: available_bytes < self.policy.reserve_bytes,
            changed: previous != self.budget,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_tracks_replacements_and_recovers_after_saturation() {
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let mut ledger = CellByteLedger::default();
        ledger.insert(a, u64::MAX);
        ledger.insert(b, 20);
        assert_eq!(ledger.total(), u64::MAX);
        ledger.insert(a, 10);
        assert_eq!(ledger.total(), 30);
        ledger.remove(&a);
        ledger.remove(&a);
        assert_eq!(ledger.total(), 20);
    }

    #[test]
    #[ignore = "release-mode synthetic resident accounting benchmark"]
    fn ledger_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut ledger = CellByteLedger::default();
        let mut reference = BTreeMap::new();
        for x in 0..30_000 {
            let cell = CellCoord { x, z: 0 };
            let bytes = (x as u64 % 1000) + 1;
            ledger.insert(cell, bytes);
            reference.insert(cell, bytes);
        }
        let start = Instant::now();
        let mut indexed = 0u64;
        for _ in 0..500 {
            indexed = indexed.wrapping_add(black_box(ledger.total()));
        }
        let indexed_time = start.elapsed();
        let start = Instant::now();
        let mut linear = 0u64;
        for _ in 0..500 {
            linear = linear.wrapping_add(black_box(reference.values().copied().sum::<u64>()));
        }
        let linear_time = start.elapsed();
        assert_eq!(indexed, linear);
        eprintln!("30,000 cells, 500 totals: ledger {indexed_time:?}, linear {linear_time:?}");
    }

    fn policy() -> WorldMemoryPolicy {
        WorldMemoryPolicy {
            min_bytes: 100,
            max_bytes: 1000,
            reserve_bytes: 200,
            recovery_step_bytes: 100,
            recovery_samples: 3,
        }
    }

    #[test]
    fn pressure_reduces_immediately_and_recovery_is_hysteretic() {
        let mut governor = WorldMemoryGovernor::new(policy()).unwrap();
        let low = governor.sample(300, 150);
        assert_eq!(low.budget_bytes, 250);
        assert!(low.below_reserve && low.changed);
        assert_eq!(governor.sample(250, 900).budget_bytes, 250);
        assert_eq!(governor.sample(350, 100).budget_bytes, 250);
        for _ in 0..2 {
            assert_eq!(governor.sample(250, 900).budget_bytes, 250);
        }
        assert_eq!(governor.sample(250, 900).budget_bytes, 350);
        assert_eq!(governor.sample(0, 0).budget_bytes, 100);
        assert_eq!(governor.sample(u64::MAX, u64::MAX).target_bytes, 1000);
    }

    #[test]
    fn rejects_invalid_policy() {
        assert!(WorldMemoryGovernor::new(WorldMemoryPolicy {
            min_bytes: 0,
            ..policy()
        })
        .is_err());
        assert!(WorldMemoryGovernor::new(WorldMemoryPolicy {
            max_bytes: 99,
            ..policy()
        })
        .is_err());
        assert!(WorldMemoryGovernor::new(WorldMemoryPolicy {
            recovery_samples: 0,
            ..policy()
        })
        .is_err());
        assert!(WorldMemoryGovernor::new(WorldMemoryPolicy {
            recovery_step_bytes: 0,
            ..policy()
        })
        .is_err());
    }
}
use gana_core::CellCoord;
use std::collections::BTreeMap;

/// Exact accounting across installs, edits and evictions. The wide total keeps
/// removal correct even when the public byte count saturates.
#[derive(Default)]
pub(crate) struct CellByteLedger {
    cells: BTreeMap<CellCoord, u64>,
    total: u128,
}

impl CellByteLedger {
    pub(crate) fn get(&self, cell: &CellCoord) -> Option<&u64> {
        self.cells.get(cell)
    }

    pub(crate) fn insert(&mut self, cell: CellCoord, bytes: u64) {
        if let Some(previous) = self.cells.insert(cell, bytes) {
            self.total -= u128::from(previous);
        }
        self.total += u128::from(bytes);
    }

    pub(crate) fn remove(&mut self, cell: &CellCoord) {
        if let Some(previous) = self.cells.remove(cell) {
            self.total -= u128::from(previous);
        }
    }

    pub(crate) fn total(&self) -> u64 {
        self.total.min(u128::from(u64::MAX)) as u64
    }
}
