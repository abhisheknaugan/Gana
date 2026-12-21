//! Explicit resource accounting for allocations owned by engine subsystems.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryKind {
    Geometry,
    Textures,
    Audio,
    World,
    Animation,
    Transient,
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    pub current: usize,
    pub peak: usize,
    pub allocations: usize,
}

#[derive(Clone, Debug, Default)]
pub struct MemorySnapshot {
    pub total: MemoryUsage,
    pub categories: BTreeMap<MemoryKind, MemoryUsage>,
    pub limit: Option<usize>,
    pub category_limits: BTreeMap<MemoryKind, usize>,
}

#[derive(Clone)]
pub struct MemoryTracker(Arc<Mutex<MemorySnapshot>>);

/// Releases its accounted bytes when dropped. The owner controls actual allocation.
pub struct MemoryReservation {
    tracker: MemoryTracker,
    kind: MemoryKind,
    bytes: usize,
}

impl MemoryTracker {
    pub fn new(limit: Option<usize>) -> Self {
        Self(Arc::new(Mutex::new(MemorySnapshot {
            limit,
            ..Default::default()
        })))
    }

    pub fn snapshot(&self) -> MemorySnapshot {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Set or remove a category budget. Existing reservations are never evicted.
    pub fn set_category_limit(&self, kind: MemoryKind, limit: Option<usize>) -> bool {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let current = state.categories.get(&kind).map_or(0, |v| v.current);
        if limit.is_some_and(|n| n < current) {
            return false;
        }
        if let Some(limit) = limit {
            state.category_limits.insert(kind, limit);
        } else {
            state.category_limits.remove(&kind);
        }
        true
    }

    pub fn reserve(&self, kind: MemoryKind, bytes: usize) -> Option<MemoryReservation> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let total = state.total.current.checked_add(bytes)?;
        if state.limit.is_some_and(|limit| total > limit) {
            return None;
        }
        let category_total = state
            .categories
            .get(&kind)
            .map_or(0, |v| v.current)
            .checked_add(bytes)?;
        if state
            .category_limits
            .get(&kind)
            .is_some_and(|limit| category_total > *limit)
        {
            return None;
        }
        state.total.current = total;
        state.total.peak = state.total.peak.max(total);
        state.total.allocations += 1;
        let category = state.categories.entry(kind).or_default();
        category.current += bytes;
        category.peak = category.peak.max(category.current);
        category.allocations += 1;
        Some(MemoryReservation {
            tracker: self.clone(),
            kind,
            bytes,
        })
    }
}

impl MemoryReservation {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// A failed growth leaves the existing reservation intact.
    pub fn resize(&mut self, bytes: usize) -> bool {
        let mut state = self.tracker.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(total) = (state.total.current - self.bytes).checked_add(bytes) else {
            return false;
        };
        if state.limit.is_some_and(|limit| total > limit) {
            return false;
        }
        let category_total = state.categories[&self.kind].current - self.bytes + bytes;
        if state
            .category_limits
            .get(&self.kind)
            .is_some_and(|limit| category_total > *limit)
        {
            return false;
        }
        state.total.current = total;
        state.total.peak = state.total.peak.max(total);
        let category = state.categories.get_mut(&self.kind).unwrap();
        category.current = category.current - self.bytes + bytes;
        category.peak = category.peak.max(category.current);
        self.bytes = bytes;
        true
    }
}

impl Drop for MemoryReservation {
    fn drop(&mut self) {
        let mut state = self.tracker.0.lock().unwrap_or_else(|e| e.into_inner());
        state.total.current -= self.bytes;
        state.total.allocations -= 1;
        let category = state.categories.get_mut(&self.kind).unwrap();
        category.current -= self.bytes;
        category.allocations -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_budgets_apply_to_growth_and_leave_other_categories_available() {
        let tracker = MemoryTracker::new(Some(100));
        assert!(tracker.set_category_limit(MemoryKind::Audio, Some(20)));
        let mut audio = tracker.reserve(MemoryKind::Audio, 15).unwrap();
        assert!(!audio.resize(21));
        assert!(!tracker.set_category_limit(MemoryKind::Audio, Some(14)));
        assert!(tracker.reserve(MemoryKind::Audio, 6).is_none());
        let _world = tracker.reserve(MemoryKind::World, 50).unwrap();
        assert!(tracker.set_category_limit(MemoryKind::Audio, None));
        assert!(audio.resize(30));
    }

    #[test]
    fn reservations_enforce_budget_and_release_on_drop() {
        let tracker = MemoryTracker::new(Some(100));
        let mut a = tracker.reserve(MemoryKind::Geometry, 60).unwrap();
        let b = tracker.reserve(MemoryKind::Textures, 30).unwrap();
        assert!(!a.resize(80));
        assert_eq!(a.bytes(), 60);
        drop(b);
        assert!(a.resize(80));
        assert_eq!(tracker.snapshot().total.peak, 90);
        drop(a);
        assert_eq!(tracker.snapshot().total.current, 0);
        assert_eq!(tracker.snapshot().total.allocations, 0);
    }

    #[test]
    fn concurrent_reservations_share_the_limit() {
        let tracker = MemoryTracker::new(Some(8));
        let first = tracker.reserve(MemoryKind::World, 8).unwrap();
        let other = tracker.clone();
        assert!(
            !std::thread::spawn(move || other.reserve(MemoryKind::Audio, 1).is_some())
                .join()
                .unwrap()
        );
        drop(first);
        let _audio = tracker.reserve(MemoryKind::Audio, 1).unwrap();
        assert!(tracker.reserve(MemoryKind::Other, usize::MAX).is_none());
    }
}
