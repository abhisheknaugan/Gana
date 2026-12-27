use std::{collections::VecDeque, time::Duration};

const LATENCY_SAMPLES: usize = 256;

/// Cumulative streaming counters and recent end-to-end load latency.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldStreamMetrics {
    pub updates: u64,
    pub submitted: u64,
    pub cancelled: u64,
    pub loaded: u64,
    pub unloaded: u64,
    pub failed: u64,
    /// Decoded load results rejected before installation by a budget.
    pub budget_rejected: u64,
    /// Requests postponed until cancelled or completed work releases a slot.
    pub deferred_loads: u64,
    pub latency_samples: usize,
    pub latency_p50: Duration,
    pub latency_p95: Duration,
    pub latency_max: Duration,
    /// Jobs actually started by the loader, including failed or cancelled work.
    pub worker_samples: usize,
    pub queue_p50: Duration,
    pub queue_p95: Duration,
    pub worker_p50: Duration,
    pub worker_p95: Duration,
    pub worker_max: Duration,
}

#[derive(Default)]
pub(crate) struct StreamMetrics {
    totals: WorldStreamMetrics,
    latencies: VecDeque<Duration>,
    worker: VecDeque<crate::LoadTiming>,
}

impl StreamMetrics {
    pub(crate) fn record_worker(&mut self, timing: Option<crate::LoadTiming>) {
        if let Some(timing) = timing {
            if self.worker.len() == LATENCY_SAMPLES {
                self.worker.pop_front();
            }
            self.worker.push_back(timing);
        }
    }

    pub(crate) fn record(
        &mut self,
        submitted: usize,
        cancelled: usize,
        update: &crate::WorldUpdate,
    ) {
        self.totals.updates = self.totals.updates.saturating_add(1);
        self.totals.submitted = self.totals.submitted.saturating_add(submitted as u64);
        self.totals.cancelled = self.totals.cancelled.saturating_add(cancelled as u64);
        self.totals.loaded = self
            .totals
            .loaded
            .saturating_add(update.loaded.len() as u64);
        self.totals.unloaded = self
            .totals
            .unloaded
            .saturating_add(update.unloaded.len() as u64);
        self.totals.failed = self
            .totals
            .failed
            .saturating_add(update.failed.len() as u64);
        self.totals.budget_rejected = self
            .totals
            .budget_rejected
            .saturating_add(update.budget_rejected.len() as u64);
        self.totals.deferred_loads = self
            .totals
            .deferred_loads
            .saturating_add(update.deferred_loads.len() as u64);
        for &(_, latency) in &update.load_latencies {
            if self.latencies.len() == LATENCY_SAMPLES {
                self.latencies.pop_front();
            }
            self.latencies.push_back(latency);
        }
    }

    pub(crate) fn record_cancelled(&mut self, count: usize) {
        self.totals.cancelled = self.totals.cancelled.saturating_add(count as u64);
    }

    pub(crate) fn snapshot(&self) -> WorldStreamMetrics {
        let mut values: Vec<_> = self.latencies.iter().copied().collect();
        values.sort_unstable();
        let percentile = |values: &[Duration], percent: usize| {
            if values.is_empty() {
                Duration::ZERO
            } else {
                values[(values.len() * percent).div_ceil(100).saturating_sub(1)]
            }
        };
        let mut queue: Vec<_> = self.worker.iter().map(|t| t.queue).collect();
        let mut worker: Vec<_> = self.worker.iter().map(|t| t.work).collect();
        queue.sort_unstable();
        worker.sort_unstable();
        WorldStreamMetrics {
            latency_samples: values.len(),
            latency_p50: percentile(&values, 50),
            latency_p95: percentile(&values, 95),
            latency_max: values.last().copied().unwrap_or_default(),
            worker_samples: worker.len(),
            queue_p50: percentile(&queue, 50),
            queue_p95: percentile(&queue, 95),
            worker_p50: percentile(&worker, 50),
            worker_p95: percentile(&worker, 95),
            worker_max: worker.last().copied().unwrap_or_default(),
            ..self.totals
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::CellCoord;

    #[test]
    fn stream_metrics_bound_samples_and_report_percentiles() {
        let mut metrics = StreamMetrics::default();
        assert_eq!(metrics.snapshot(), WorldStreamMetrics::default());
        for i in 1..=300 {
            metrics.record_worker(Some(crate::LoadTiming {
                queue: Duration::from_millis(i as u64),
                work: Duration::from_millis(i as u64 * 2),
            }));
            metrics.record_worker(None);
            let update = crate::WorldUpdate {
                loaded: vec![CellCoord { x: i, z: 0 }],
                budget_rejected: vec![CellCoord { x: i, z: 1 }],
                load_latencies: vec![(CellCoord { x: i, z: 0 }, Duration::from_millis(i as u64))],
                ..Default::default()
            };
            metrics.record(1, 2, &update);
        }
        let snapshot = metrics.snapshot();
        assert_eq!(snapshot.updates, 300);
        assert_eq!(snapshot.submitted, 300);
        assert_eq!(snapshot.cancelled, 600);
        assert_eq!(snapshot.loaded, 300);
        assert_eq!(snapshot.budget_rejected, 300);
        assert_eq!(snapshot.latency_samples, 256);
        assert_eq!(snapshot.latency_p50, Duration::from_millis(172));
        assert_eq!(snapshot.latency_p95, Duration::from_millis(288));
        assert_eq!(snapshot.latency_max, Duration::from_millis(300));
        assert_eq!(snapshot.worker_samples, 256);
        assert_eq!(snapshot.queue_p95, Duration::from_millis(288));
        assert_eq!(snapshot.worker_p50, Duration::from_millis(344));
        assert_eq!(snapshot.worker_max, Duration::from_millis(600));
    }
}
