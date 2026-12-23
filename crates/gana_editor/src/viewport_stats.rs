//! Bounded CPU submission timings and viewport target estimates.
use std::{collections::VecDeque, time::Duration};

const HISTORY: usize = 120;

pub fn transform_label(update: gana_core::WorldTransformUpdate) -> String {
    use gana_core::WorldTransformUpdate::*;
    match update {
        Invalid => "Transforms / invalid scene".into(),
        Cached => "Transforms / cached".into(),
        Incremental { recomposed } => format!("Transforms / {recomposed} updated"),
        Rebuilt { objects } => format!("Transforms / {objects} rebuilt"),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub median_ms: f64,
    pub p95_ms: f64,
    pub samples: usize,
}

#[derive(Default)]
pub struct FrameHistory {
    times: VecDeque<f64>,
    frames: usize,
    snapshot: Snapshot,
}

impl FrameHistory {
    pub fn record(&mut self, elapsed: Duration) -> Snapshot {
        if self.times.len() == HISTORY {
            self.times.pop_front();
        }
        self.times.push_back(elapsed.as_secs_f64() * 1000.);
        self.frames = self.frames.wrapping_add(1);
        if self.frames == 1 || self.frames.is_multiple_of(15) {
            let mut sorted: Vec<_> = self.times.iter().copied().collect();
            sorted.sort_by(f64::total_cmp);
            let n = sorted.len();
            self.snapshot = Snapshot {
                median_ms: (sorted[(n - 1) / 2] + sorted[n / 2]) * 0.5,
                p95_ms: sorted[(n * 95).div_ceil(100) - 1],
                samples: n,
            };
        }
        self.snapshot
    }
}

/// Approximate bytes for RGBA16F scene, 24-bit depth rounded to four bytes,
/// and two half-resolution RGBA16F bloom targets. Driver overhead is excluded.
pub fn target_bytes(width: i32, height: i32, bloom: bool) -> u64 {
    let w = width.max(1) as u64;
    let h = height.max(1) as u64;
    let scene = w.saturating_mul(h).saturating_mul(12);
    let blur = if bloom {
        w.div_ceil(2)
            .saturating_mul(h.div_ceil(2))
            .saturating_mul(16)
    } else {
        0
    };
    scene.saturating_add(blur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_labels_distinguish_cache_results() {
        use gana_core::WorldTransformUpdate::*;
        assert_eq!(transform_label(Cached), "Transforms / cached");
        assert_eq!(
            transform_label(Incremental { recomposed: 3 }),
            "Transforms / 3 updated"
        );
        assert_eq!(
            transform_label(Rebuilt { objects: 9 }),
            "Transforms / 9 rebuilt"
        );
        assert_eq!(transform_label(Invalid), "Transforms / invalid scene");
    }

    #[test]
    fn history_is_bounded_and_reports_percentiles() {
        let mut history = FrameHistory::default();
        let first = history.record(Duration::from_millis(1));
        assert_eq!(first.samples, 1);
        for _ in 0..134 {
            history.record(Duration::from_millis(2));
        }
        let snapshot = history.record(Duration::from_millis(2));
        assert_eq!(snapshot.samples, HISTORY);
        assert_eq!(snapshot.median_ms, 2.);
        assert_eq!(snapshot.p95_ms, 2.);
    }

    #[test]
    fn target_estimate_accounts_for_odd_bloom_sizes() {
        assert_eq!(target_bytes(3, 3, false), 108);
        assert_eq!(target_bytes(3, 3, true), 172);
        assert!(target_bytes(1920, 1080, true) > target_bytes(1920, 1080, false));
    }
}
