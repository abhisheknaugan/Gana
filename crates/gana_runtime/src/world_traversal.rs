//! Headless acceptance checks for streaming an exported world along a route.
use crate::{StreamConfig, StreamedWorld, WorldBundle, WorldStreamMetrics, WorldStreamOptions};
use gana_core::CellCoord;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct WorldTraversalStop {
    pub observer: [f64; 2],
    /// Cells that must be resident after this stop settles.
    pub required_cells: Vec<CellCoord>,
    /// Scene-local object IDs required in the resident cells.
    pub required_objects: Vec<u64>,
}

/// Optional linear movement between stops. Each sample updates the live worker.
#[derive(Clone, Copy, Debug)]
pub struct WorldTraversalMotion {
    pub samples_per_segment: usize,
    pub interval: Duration,
}

#[derive(Clone, Debug)]
pub struct WorldTraversalStopReport {
    pub observer: [f64; 2],
    pub elapsed: Duration,
    pub resident_cells: usize,
    pub serialized_bytes: u64,
    pub estimated_bytes: u64,
    pub peak_serialized_bytes: u64,
    pub peak_estimated_bytes: u64,
    /// Completed cell loads observed during movement and settling at this stop.
    pub load_samples: usize,
    /// Installations and removals observed during movement and settling.
    pub installed_cells: usize,
    pub unloaded_cells: usize,
    pub slowest_load: Option<WorldTraversalLoadPeak>,
    /// Cells loaded again after an earlier installation on this route.
    pub reloaded_cells: usize,
    /// Repeated installations by cell, in coordinate order.
    pub reload_counts: Vec<(CellCoord, usize)>,
    pub budget_excluded: usize,
    pub snapshot_checked: bool,
    pub missing_cells: Vec<CellCoord>,
    pub missing_objects: Vec<u64>,
    pub errors: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldTraversalLoadPeak {
    pub cell: CellCoord,
    pub latency: Duration,
}

#[derive(Default)]
struct StopLoads {
    samples: usize,
    installed: usize,
    unloaded: usize,
    peak: Option<WorldTraversalLoadPeak>,
    reloads: usize,
    reload_counts: BTreeMap<CellCoord, usize>,
}

impl StopLoads {
    fn record_unloads(&mut self, count: usize) {
        self.unloaded = self.unloaded.saturating_add(count);
    }

    fn record(
        &mut self,
        cells: &[CellCoord],
        loads: &[(CellCoord, Duration)],
        seen: &mut HashSet<CellCoord>,
    ) {
        self.installed = self.installed.saturating_add(cells.len());
        for &cell in cells {
            if !seen.insert(cell) {
                self.reloads = self.reloads.saturating_add(1);
                let count = self.reload_counts.entry(cell).or_default();
                *count = count.saturating_add(1);
            }
        }
        for &(cell, latency) in loads {
            self.samples = self.samples.saturating_add(1);
            if self.peak.is_none_or(|old| latency > old.latency) {
                self.peak = Some(WorldTraversalLoadPeak { cell, latency });
            }
        }
    }
}

/// Optional limits on cell installations and removals at each route stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldTraversalChurnLimits {
    pub installations: Option<usize>,
    pub removals: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTraversalChurnKind {
    Installations,
    Removals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldTraversalChurnViolation {
    pub stop_index: usize,
    pub kind: WorldTraversalChurnKind,
    pub count: usize,
    pub limit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldTraversalLoadViolation {
    pub stop_index: usize,
    pub peak: WorldTraversalLoadPeak,
    pub limit: Duration,
}

#[derive(Clone, Debug)]
pub struct WorldTraversalReport {
    pub stops: Vec<WorldTraversalStopReport>,
    pub metrics: WorldStreamMetrics,
}

/// Optional peak resident memory limits for each sampled route stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldTraversalMemoryLimits {
    pub serialized_bytes: Option<u64>,
    pub estimated_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTraversalMemoryKind {
    Serialized,
    Estimated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldTraversalMemoryViolation {
    pub stop_index: usize,
    pub kind: WorldTraversalMemoryKind,
    pub peak_bytes: u64,
    pub limit_bytes: u64,
}

/// A stop whose measured wall time exceeded the requested budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldTraversalTimeViolation {
    pub stop_index: usize,
    pub elapsed: Duration,
    pub limit: Duration,
}

impl WorldTraversalReport {
    /// Number of repeated cell installations over the entire route.
    pub fn cell_reloads(&self) -> usize {
        self.stops.iter().fold(0usize, |total, stop| {
            total.saturating_add(stop.reloaded_cells)
        })
    }

    /// Check per-stop streaming churn, including movement samples.
    pub fn churn_budget_violations(
        &self,
        limits: WorldTraversalChurnLimits,
    ) -> Vec<WorldTraversalChurnViolation> {
        let mut violations = Vec::new();
        for (stop_index, stop) in self.stops.iter().enumerate() {
            for (kind, count, limit) in [
                (
                    WorldTraversalChurnKind::Installations,
                    stop.installed_cells,
                    limits.installations,
                ),
                (
                    WorldTraversalChurnKind::Removals,
                    stop.unloaded_cells,
                    limits.removals,
                ),
            ] {
                if let Some(limit) = limit.filter(|limit| count > *limit) {
                    violations.push(WorldTraversalChurnViolation {
                        stop_index,
                        kind,
                        count,
                        limit,
                    });
                }
            }
        }
        violations
    }

    /// Find any completed cell load exceeding the limit, including loads
    /// that have since fallen out of the streaming metrics' rolling window.
    pub fn load_budget_violations(&self, limit: Duration) -> Vec<WorldTraversalLoadViolation> {
        self.stops
            .iter()
            .enumerate()
            .filter_map(|(stop_index, stop)| {
                stop.slowest_load
                    .filter(|peak| peak.latency > limit)
                    .map(|peak| WorldTraversalLoadViolation {
                        stop_index,
                        peak,
                        limit,
                    })
            })
            .collect()
    }

    /// Includes movement, settling and optional snapshot validation time.
    /// Equality passes. Wall time is sensitive to machine load.
    pub fn time_budget_violations(&self, limit: Duration) -> Vec<WorldTraversalTimeViolation> {
        self.stops
            .iter()
            .enumerate()
            .filter_map(|(stop_index, stop)| {
                (stop.elapsed > limit).then_some(WorldTraversalTimeViolation {
                    stop_index,
                    elapsed: stop.elapsed,
                    limit,
                })
            })
            .collect()
    }

    /// Check peaks observed during movement and settling. Equality passes.
    pub fn memory_budget_violations(
        &self,
        limits: WorldTraversalMemoryLimits,
    ) -> Vec<WorldTraversalMemoryViolation> {
        let mut violations = Vec::new();
        for (stop_index, stop) in self.stops.iter().enumerate() {
            for (kind, peak_bytes, limit) in [
                (
                    WorldTraversalMemoryKind::Serialized,
                    stop.peak_serialized_bytes,
                    limits.serialized_bytes,
                ),
                (
                    WorldTraversalMemoryKind::Estimated,
                    stop.peak_estimated_bytes,
                    limits.estimated_bytes,
                ),
            ] {
                if let Some(limit_bytes) = limit.filter(|limit| peak_bytes > *limit) {
                    violations.push(WorldTraversalMemoryViolation {
                        stop_index,
                        kind,
                        peak_bytes,
                        limit_bytes,
                    });
                }
            }
        }
        violations
    }

    pub fn is_valid(&self) -> bool {
        self.stops.iter().all(|stop| {
            stop.errors.is_empty()
                && stop.missing_cells.is_empty()
                && stop.missing_objects.is_empty()
        })
    }
}

/// Stream each stop until the loader is idle, or until its timeout expires.
/// This measures local IO and installation, not rendering or gameplay.
pub fn verify_world_traversal(
    bundle: WorldBundle,
    config: StreamConfig,
    options: WorldStreamOptions,
    stops: &[WorldTraversalStop],
    timeout: Duration,
    check_snapshot: bool,
    motion: Option<WorldTraversalMotion>,
) -> Result<WorldTraversalReport, String> {
    if stops.is_empty()
        || stops.len() > 10_000
        || timeout.is_zero()
        || timeout > Duration::from_secs(60)
        || stops.iter().any(|stop| {
            stop.observer.iter().any(|v| !v.is_finite())
                || stop.required_cells.len() > 100_000
                || stop.required_objects.len() > 100_000
                || stop.required_objects.contains(&0)
        })
    {
        return Err("Invalid world traversal route or timeout".into());
    }
    if let Some(motion) = motion {
        let samples = stops
            .len()
            .saturating_sub(1)
            .checked_mul(motion.samples_per_segment);
        if !(1..=1000).contains(&motion.samples_per_segment)
            || motion.interval.is_zero()
            || motion.interval > Duration::from_millis(100)
            || samples.is_none_or(|n| {
                n > 10_000 || motion.interval.saturating_mul(n as u32) > Duration::from_secs(60)
            })
        {
            return Err("Invalid world traversal motion limits".into());
        }
    }
    for stop in stops {
        for &cell in &stop.required_cells {
            if bundle.catalog.coverage(cell).is_none() {
                return Err(format!("Unknown required cell ({}, {})", cell.x, cell.z));
            }
        }
    }
    let mut world = StreamedWorld::with_options(bundle, config, options, None)?;
    let mut reports = Vec::new();
    let mut seen_loads = HashSet::new();
    for (index, stop) in stops.iter().enumerate() {
        let start = Instant::now();
        let mut errors = Vec::new();
        let mut loads = StopLoads::default();
        let (mut peak_serialized_bytes, mut peak_estimated_bytes) = (0, 0);
        if let (Some(motion), Some(previous)) = (motion, index.checked_sub(1).map(|i| &stops[i])) {
            for sample in 1..=motion.samples_per_segment {
                let t = sample as f64 / motion.samples_per_segment as f64;
                let observer = std::array::from_fn(|axis| {
                    previous.observer[axis] * (1. - t) + stop.observer[axis] * t
                });
                match world.update(observer) {
                    Ok(update) => {
                        loads.record(&update.loaded, &update.load_latencies, &mut seen_loads);
                        loads.record_unloads(update.unloaded.len());
                        for (cell, error) in update.failed {
                            errors.push(format!("Cell ({}, {}): {error}", cell.x, cell.z));
                        }
                        let diagnostics = world.diagnostics();
                        peak_serialized_bytes =
                            peak_serialized_bytes.max(diagnostics.serialized_bytes);
                        peak_estimated_bytes =
                            peak_estimated_bytes.max(diagnostics.estimated_bytes);
                    }
                    Err(error) => errors.push(error),
                }
                if !errors.is_empty() {
                    break;
                }
                std::thread::sleep(motion.interval);
            }
        }
        let settle_start = Instant::now();
        while errors.is_empty() {
            match world.update(stop.observer) {
                Ok(update) => {
                    loads.record(&update.loaded, &update.load_latencies, &mut seen_loads);
                    loads.record_unloads(update.unloaded.len());
                    let diagnostics = world.diagnostics();
                    peak_serialized_bytes = peak_serialized_bytes.max(diagnostics.serialized_bytes);
                    peak_estimated_bytes = peak_estimated_bytes.max(diagnostics.estimated_bytes);
                    for (cell, error) in update.failed {
                        errors.push(format!("Cell ({}, {}): {error}", cell.x, cell.z));
                    }
                    if !errors.is_empty()
                        || (world.diagnostics().pending_loads == 0
                            && update.loaded.is_empty()
                            && update.unloaded.is_empty()
                            && update.deferred_loads.is_empty())
                    {
                        break;
                    }
                }
                Err(error) => {
                    errors.push(error);
                    break;
                }
            }
            if settle_start.elapsed() >= timeout {
                errors.push("Streaming did not settle before the timeout".into());
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let missing_cells = stop
            .required_cells
            .iter()
            .copied()
            .filter(|cell| !world.cells().contains_key(cell))
            .collect();
        let missing_objects = if stop.required_objects.is_empty() {
            Vec::new()
        } else {
            let resident: std::collections::HashSet<_> = world
                .cells()
                .values()
                .flat_map(|scene| scene.objects.iter().map(|object| object.id))
                .collect();
            stop.required_objects
                .iter()
                .copied()
                .filter(|id| !resident.contains(id))
                .collect()
        };
        let mut snapshot_checked = false;
        if check_snapshot && errors.is_empty() {
            match world.snapshot() {
                Ok(_) => snapshot_checked = true,
                Err(error) => errors.push(format!("World snapshot: {error}")),
            }
        }
        let diagnostics = world.diagnostics();
        reports.push(WorldTraversalStopReport {
            observer: stop.observer,
            elapsed: start.elapsed(),
            resident_cells: diagnostics.resident_cells,
            serialized_bytes: diagnostics.serialized_bytes,
            estimated_bytes: diagnostics.estimated_bytes,
            peak_serialized_bytes,
            peak_estimated_bytes,
            load_samples: loads.samples,
            installed_cells: loads.installed,
            unloaded_cells: loads.unloaded,
            slowest_load: loads.peak,
            reloaded_cells: loads.reloads,
            reload_counts: loads.reload_counts.into_iter().collect(),
            budget_excluded: diagnostics.excluded_cells,
            snapshot_checked,
            missing_cells,
            missing_objects,
            errors,
        });
        if !reports.last().unwrap().errors.is_empty() {
            break;
        }
    }
    let metrics = world.stream_metrics();
    world.shutdown()?;
    Ok(WorldTraversalReport {
        stops: reports,
        metrics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_count_repeated_installations_across_stops() {
        let a = CellCoord { x: 0, z: 0 };
        let b = CellCoord { x: 1, z: 0 };
        let mut seen = HashSet::new();
        let mut first = StopLoads::default();
        first.record(&[a, b], &[], &mut seen);
        let mut second = StopLoads::default();
        second.record(&[a, a], &[], &mut seen);
        assert_eq!(first.reloads, 0);
        assert_eq!(second.reloads, 2);
        assert_eq!(second.reload_counts.get(&a), Some(&2));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn churn_budgets_count_every_installation_and_removal() {
        let a = CellCoord { x: 0, z: 0 };
        let mut loads = StopLoads::default();
        let mut seen = HashSet::new();
        loads.record(&[a, a], &[], &mut seen);
        loads.record_unloads(3);
        assert_eq!((loads.installed, loads.unloaded, loads.reloads), (2, 3, 1));
        let stop = WorldTraversalStopReport {
            observer: [0.; 2],
            elapsed: Duration::ZERO,
            resident_cells: 0,
            serialized_bytes: 0,
            estimated_bytes: 0,
            peak_serialized_bytes: 0,
            peak_estimated_bytes: 0,
            load_samples: 0,
            installed_cells: loads.installed,
            unloaded_cells: loads.unloaded,
            slowest_load: None,
            reloaded_cells: 1,
            reload_counts: vec![(a, 1)],
            budget_excluded: 0,
            snapshot_checked: false,
            missing_cells: vec![],
            missing_objects: vec![],
            errors: vec![],
        };
        let report = WorldTraversalReport {
            stops: vec![stop],
            metrics: Default::default(),
        };
        assert!(report
            .churn_budget_violations(WorldTraversalChurnLimits {
                installations: Some(2),
                removals: Some(3),
            })
            .is_empty());
        assert_eq!(
            report
                .churn_budget_violations(WorldTraversalChurnLimits {
                    installations: Some(1),
                    removals: Some(0),
                })
                .len(),
            2
        );
    }

    #[test]
    fn load_budget_retains_early_peaks() {
        let first = CellCoord { x: 1, z: 2 };
        let later = CellCoord { x: 3, z: 4 };
        let mut loads = StopLoads::default();
        let mut seen = HashSet::new();
        loads.record(&[first], &[(first, Duration::from_millis(20))], &mut seen);
        loads.record(
            &[],
            &vec![(later, Duration::from_millis(10)); 300],
            &mut seen,
        );
        loads.record(&[], &[(later, Duration::from_millis(20))], &mut seen);
        assert_eq!(loads.samples, 302);
        assert_eq!(loads.peak.unwrap().cell, first);
        let stop = WorldTraversalStopReport {
            observer: [0.; 2],
            elapsed: Duration::ZERO,
            resident_cells: 0,
            serialized_bytes: 0,
            estimated_bytes: 0,
            peak_serialized_bytes: 0,
            peak_estimated_bytes: 0,
            load_samples: loads.samples,
            installed_cells: loads.installed,
            unloaded_cells: loads.unloaded,
            slowest_load: loads.peak,
            reloaded_cells: loads.reloads,
            reload_counts: loads.reload_counts.into_iter().collect(),
            budget_excluded: 0,
            snapshot_checked: false,
            missing_cells: vec![],
            missing_objects: vec![],
            errors: vec![],
        };
        let report = WorldTraversalReport {
            stops: vec![stop],
            metrics: Default::default(),
        };
        assert!(report
            .load_budget_violations(Duration::from_millis(20))
            .is_empty());
        assert_eq!(
            report.load_budget_violations(Duration::from_millis(19)),
            vec![WorldTraversalLoadViolation {
                stop_index: 0,
                peak: WorldTraversalLoadPeak {
                    cell: first,
                    latency: Duration::from_millis(20)
                },
                limit: Duration::from_millis(19),
            }]
        );
    }

    #[test]
    fn time_budget_reports_only_stops_exceeding_limit() {
        let stop = WorldTraversalStopReport {
            observer: [0.; 2],
            elapsed: Duration::from_millis(10),
            resident_cells: 0,
            serialized_bytes: 0,
            estimated_bytes: 0,
            peak_serialized_bytes: 0,
            peak_estimated_bytes: 0,
            load_samples: 0,
            installed_cells: 0,
            unloaded_cells: 0,
            slowest_load: None,
            reloaded_cells: 0,
            reload_counts: vec![],
            budget_excluded: 0,
            snapshot_checked: false,
            missing_cells: vec![],
            missing_objects: vec![],
            errors: vec![],
        };
        let report = WorldTraversalReport {
            stops: vec![
                stop.clone(),
                WorldTraversalStopReport {
                    elapsed: Duration::from_millis(11),
                    ..stop
                },
            ],
            metrics: Default::default(),
        };
        assert_eq!(
            report.time_budget_violations(Duration::from_millis(10)),
            vec![WorldTraversalTimeViolation {
                stop_index: 1,
                elapsed: Duration::from_millis(11),
                limit: Duration::from_millis(10)
            }]
        );
    }

    #[test]
    fn memory_budgets_use_peaks_and_allow_exact_limits() {
        let stop = WorldTraversalStopReport {
            observer: [0.; 2],
            elapsed: Duration::ZERO,
            resident_cells: 1,
            serialized_bytes: 10,
            estimated_bytes: 20,
            peak_serialized_bytes: 30,
            peak_estimated_bytes: 40,
            load_samples: 0,
            installed_cells: 0,
            unloaded_cells: 0,
            slowest_load: None,
            reloaded_cells: 0,
            reload_counts: vec![],
            budget_excluded: 0,
            snapshot_checked: false,
            missing_cells: vec![],
            missing_objects: vec![],
            errors: vec![],
        };
        let report = WorldTraversalReport {
            stops: vec![stop],
            metrics: Default::default(),
        };
        assert!(report
            .memory_budget_violations(WorldTraversalMemoryLimits {
                serialized_bytes: Some(30),
                estimated_bytes: Some(40),
            })
            .is_empty());
        assert_eq!(
            report.memory_budget_violations(WorldTraversalMemoryLimits {
                serialized_bytes: Some(29),
                estimated_bytes: None,
            }),
            vec![WorldTraversalMemoryViolation {
                stop_index: 0,
                kind: WorldTraversalMemoryKind::Serialized,
                peak_bytes: 30,
                limit_bytes: 29,
            }]
        );
        assert!(report
            .memory_budget_violations(Default::default())
            .is_empty());
    }
}
