use gana_core::{CellCoord, PartitionBounds, WorldCellCatalog, WorldOrigin, WorldPartition};
use std::collections::{BTreeMap, BTreeSet};

fn bounds_distance(a: PartitionBounds, min: [f64; 2], max: [f64; 2]) -> f64 {
    let dx = (a.min[0] - max[0]).max(0.).max(min[0] - a.max[0]);
    let dz = (a.min[1] - max[1]).max(0.).max(min[1] - a.max[1]);
    dx.hypot(dz)
}

struct ObserverNode {
    point: [f64; 2],
    min: [f64; 2],
    max: [f64; 2],
    children: [Option<usize>; 2],
}

/// Shared nearest-observer index for budget selection and stream planning.
pub(crate) struct ObserverIndex {
    points: Vec<[f64; 2]>,
    nodes: Vec<ObserverNode>,
    root: Option<usize>,
}

impl ObserverIndex {
    pub(crate) fn new(observers: &[[f64; 2]]) -> Result<Self, String> {
        if observers.is_empty() || observers.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Invalid world observers".into());
        }
        let mut points = observers.to_vec();
        points.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        points.dedup();
        let mut nodes = Vec::new();
        // Small observer sets are faster to scan directly.
        let root = if points.len() > 8 {
            let mut scratch = points.clone();
            Some(Self::build(&mut scratch, 0, &mut nodes))
        } else {
            None
        };
        Ok(Self {
            points,
            nodes,
            root,
        })
    }

    fn build(points: &mut [[f64; 2]], axis: usize, nodes: &mut Vec<ObserverNode>) -> usize {
        let mid = points.len() / 2;
        points.select_nth_unstable_by(mid, |a, b| a[axis].total_cmp(&b[axis]));
        let (left, rest) = points.split_at_mut(mid);
        let (point, right) = rest.split_first_mut().unwrap();
        let point = *point;
        let mut min = point;
        let mut max = point;
        let children = [left, right].map(|slice| {
            if slice.is_empty() {
                return None;
            }
            let child = Self::build(slice, 1 - axis, nodes);
            for i in 0..2 {
                min[i] = min[i].min(nodes[child].min[i]);
                max[i] = max[i].max(nodes[child].max[i]);
            }
            Some(child)
        });
        let index = nodes.len();
        nodes.push(ObserverNode {
            point,
            min,
            max,
            children,
        });
        index
    }

    pub(crate) fn points(&self) -> &[[f64; 2]] {
        &self.points
    }

    pub(crate) fn distance(&self, bounds: PartitionBounds) -> f64 {
        if let Some(root) = self.root {
            let mut best = f64::INFINITY;
            self.visit(root, bounds, &mut best);
            best
        } else {
            self.points
                .iter()
                .map(|&p| bounds_distance(bounds, p, p))
                .fold(f64::INFINITY, f64::min)
        }
    }

    fn visit(&self, index: usize, bounds: PartitionBounds, best: &mut f64) {
        let node = &self.nodes[index];
        if bounds_distance(bounds, node.min, node.max) >= *best {
            return;
        }
        *best = best.min(bounds_distance(bounds, node.point, node.point));
        let mut children = node.children.map(|child| {
            child.map(|i| {
                (
                    bounds_distance(bounds, self.nodes[i].min, self.nodes[i].max),
                    i,
                )
            })
        });
        if children[0].map_or(f64::INFINITY, |c| c.0) > children[1].map_or(f64::INFINITY, |c| c.0) {
            children.swap(0, 1);
        }
        for (distance, child) in children.into_iter().flatten() {
            if distance < *best {
                self.visit(child, bounds, best);
            }
        }
    }
}

/// World-space horizontal position and velocity in units per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldObserverMotion {
    pub position: [f64; 2],
    pub velocity: [f64; 2],
}

/// Discrete look-ahead samples along each observer's constant-velocity path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldPrediction {
    pub horizon_seconds: f64,
    pub samples: u16,
}

pub(crate) struct StreamInterest {
    current: ObserverIndex,
    predicted: Option<ObserverIndex>,
}

impl StreamInterest {
    pub(crate) fn current(points: &[[f64; 2]]) -> Result<Self, String> {
        Ok(Self {
            current: ObserverIndex::new(points)?,
            predicted: None,
        })
    }

    pub(crate) fn predicted(
        motions: &[WorldObserverMotion],
        prediction: WorldPrediction,
    ) -> Result<Self, String> {
        if !prediction.horizon_seconds.is_finite()
            || prediction.horizon_seconds <= 0.
            || prediction.samples == 0
            || motions
                .iter()
                .any(|m| !m.velocity.iter().all(|v| v.is_finite()))
        {
            return Err("Invalid world prediction".into());
        }
        let positions: Vec<_> = motions.iter().map(|m| m.position).collect();
        let current = ObserverIndex::new(&positions)?;
        let count = motions
            .len()
            .checked_mul(usize::from(prediction.samples))
            .ok_or("World prediction size overflow")?;
        let mut points = Vec::new();
        points
            .try_reserve(count)
            .map_err(|_| "World prediction allocation failed")?;
        for motion in motions {
            for sample in 1..=prediction.samples {
                let time = prediction.horizon_seconds
                    * (f64::from(sample) / f64::from(prediction.samples));
                points.push(std::array::from_fn(|axis| {
                    motion.position[axis] + motion.velocity[axis] * time
                }));
            }
        }
        Ok(Self {
            current,
            predicted: Some(ObserverIndex::new(&points)?),
        })
    }

    pub(crate) fn nearby(
        &self,
        catalog: &WorldCellCatalog,
        radius: f64,
    ) -> Result<BTreeSet<CellCoord>, String> {
        let mut cells = catalog.candidates_near_observers(self.current.points(), radius)?;
        if let Some(predicted) = &self.predicted {
            cells.extend(catalog.candidates_near_observers(predicted.points(), radius)?);
        }
        Ok(cells)
    }

    /// Current demand always precedes speculative demand within the same pin tier.
    pub(crate) fn rank(&self, bounds: PartitionBounds, limit: f64) -> Option<(u8, f64)> {
        let current = self.current.distance(bounds);
        if current <= limit {
            return Some((0, current));
        }
        let predicted = self.predicted.as_ref()?.distance(bounds);
        (predicted <= limit).then_some((1, predicted))
    }

    pub(crate) fn current_distance(&self, bounds: PartitionBounds) -> f64 {
        self.current.distance(bounds)
    }
}

/// Convert local XZ observers through one immutable origin frame before planning.
pub(crate) fn world_observers(
    origin: &WorldOrigin,
    observers: &[[f32; 3]],
) -> Result<Vec<[f64; 2]>, String> {
    if observers.is_empty() {
        return Err("Invalid world observers".into());
    }
    observers
        .iter()
        .map(|&local| {
            let world = origin.to_world(local)?;
            Ok([world[0], world[2]])
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamConfig {
    pub load_distance: f64,
    pub unload_distance: f64,
    pub max_resident: usize,
    pub max_in_flight: usize,
}

impl StreamConfig {
    fn validate(self) -> Result<(), String> {
        if !self.load_distance.is_finite()
            || !self.unload_distance.is_finite()
            || self.load_distance < 0.
            || self.unload_distance < self.load_distance
            || self.max_resident == 0
            || self.max_in_flight == 0
        {
            return Err("Invalid world streaming limits".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamAction {
    Load,
    Unload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamRequest {
    pub cell: CellCoord,
    pub ticket: u64,
    pub action: StreamAction,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamPlan {
    pub requests: Vec<StreamRequest>,
    /// Work with these tickets is no longer wanted. Discard any completed payload.
    pub cancelled: Vec<StreamRequest>,
}

/// Plans work for occupied cells. The caller performs IO and acknowledges each ticket.
#[derive(Clone, Debug)]
pub struct WorldStreamer {
    config: StreamConfig,
    cell_size: f64,
    resident: BTreeSet<CellCoord>,
    pending: BTreeMap<CellCoord, StreamRequest>,
    next_ticket: u64,
}

impl WorldStreamer {
    pub fn new(partition: &WorldPartition, config: StreamConfig) -> Result<Self, String> {
        Self::with_cell_size(partition.cell_size(), config)
    }

    pub fn for_catalog(catalog: &WorldCellCatalog, config: StreamConfig) -> Result<Self, String> {
        Self::with_cell_size(catalog.cell_size(), config)
    }

    fn with_cell_size(cell_size: f64, config: StreamConfig) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            config,
            cell_size,
            resident: BTreeSet::new(),
            pending: BTreeMap::new(),
            next_ticket: 1,
        })
    }

    pub fn resident(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.resident.iter().copied()
    }

    pub(crate) fn cancel_pending(&mut self) -> Vec<StreamRequest> {
        std::mem::take(&mut self.pending).into_values().collect()
    }

    pub(crate) fn retains(&self, cell: CellCoord) -> bool {
        self.resident.contains(&cell)
            || self
                .pending
                .get(&cell)
                .is_some_and(|request| request.action == StreamAction::Load)
    }

    pub(crate) fn pending_request(&self, cell: CellCoord) -> Option<StreamRequest> {
        self.pending.get(&cell).copied()
    }

    fn request(&mut self, cell: CellCoord, action: StreamAction) -> Result<StreamRequest, String> {
        let ticket = self.next_ticket;
        self.next_ticket = ticket.checked_add(1).ok_or("Stream ticket limit reached")?;
        let request = StreamRequest {
            cell,
            ticket,
            action,
        };
        self.pending.insert(cell, request);
        Ok(request)
    }

    /// Plan deterministically. Unloads finish before their slots can be reused.
    pub fn plan(
        &mut self,
        partition: &WorldPartition,
        observer: [f64; 2],
    ) -> Result<StreamPlan, String> {
        if self.cell_size != partition.cell_size() {
            return Err("Partition cell size changed".into());
        }
        partition.cell_at(observer)?;
        let cells = partition
            .cells_near(observer, self.config.unload_distance)?
            .into_iter()
            .map(|cell| (cell, partition.cell_bounds(cell)))
            .collect();
        self.plan_bounds(cells, observer)
    }

    /// Plan using actual content bounds, so a hierarchy can extend beyond its owner cell.
    pub fn plan_catalog(
        &mut self,
        catalog: &WorldCellCatalog,
        observer: [f64; 2],
    ) -> Result<StreamPlan, String> {
        self.plan_catalog_excluding(catalog, observer, &BTreeSet::new())
    }

    pub(crate) fn plan_catalog_excluding(
        &mut self,
        catalog: &WorldCellCatalog,
        observer: [f64; 2],
        excluded: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        self.plan_catalog_observers_excluding(catalog, &[observer], excluded)
    }

    /// Plan a shared resident set around observers such as local players.
    pub fn plan_catalog_observers(
        &mut self,
        catalog: &WorldCellCatalog,
        observers: &[[f64; 2]],
    ) -> Result<StreamPlan, String> {
        self.plan_catalog_observers_excluding(catalog, observers, &BTreeSet::new())
    }

    /// Plan using local positions from the same origin frame. Cell coordinates,
    /// coverage and tickets remain in the global world frame.
    pub fn plan_catalog_local_observers(
        &mut self,
        catalog: &WorldCellCatalog,
        origin: &WorldOrigin,
        observers: &[[f32; 3]],
    ) -> Result<StreamPlan, String> {
        let world = world_observers(origin, observers)?;
        self.plan_catalog_observers(catalog, &world)
    }

    pub(crate) fn plan_catalog_observers_excluding(
        &mut self,
        catalog: &WorldCellCatalog,
        observers: &[[f64; 2]],
        excluded: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        self.plan_catalog_observers_pinned_excluding(catalog, observers, &BTreeSet::new(), excluded)
    }

    /// Keep specific catalog cells resident alongside the observer regions.
    pub fn plan_catalog_observers_pinned(
        &mut self,
        catalog: &WorldCellCatalog,
        observers: &[[f64; 2]],
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        self.plan_catalog_observers_pinned_excluding(catalog, observers, pinned, &BTreeSet::new())
    }

    pub(crate) fn plan_catalog_observers_pinned_excluding(
        &mut self,
        catalog: &WorldCellCatalog,
        observers: &[[f64; 2]],
        pinned: &BTreeSet<CellCoord>,
        excluded: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        let observers = StreamInterest::current(observers)?;
        let nearby = observers.nearby(catalog, self.config.unload_distance)?;
        self.plan_catalog_indexed(catalog, &observers, &nearby, pinned, excluded)
    }

    pub(crate) fn plan_catalog_indexed(
        &mut self,
        catalog: &WorldCellCatalog,
        observers: &StreamInterest,
        nearby: &BTreeSet<CellCoord>,
        pinned: &BTreeSet<CellCoord>,
        excluded: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        if self.cell_size != catalog.cell_size() {
            return Err("Partition cell size changed".into());
        }
        if pinned.len() > self.config.max_resident
            || pinned
                .iter()
                .any(|cell| catalog.coverage(*cell).is_none() || excluded.contains(cell))
        {
            return Err("Invalid or unavailable pinned world cells".into());
        }
        let mut cells = BTreeMap::new();
        for &cell in nearby {
            if !excluded.contains(&cell) {
                if let Some(bounds) = catalog.coverage(cell) {
                    cells.insert(cell, bounds);
                }
            }
        }
        for &cell in pinned {
            cells.insert(
                cell,
                catalog.coverage(cell).ok_or("Unknown pinned world cell")?,
            );
        }
        let mut next = self.clone();
        let plan = next.plan_inner(cells.into_iter().collect(), observers, pinned)?;
        *self = next;
        Ok(plan)
    }

    fn plan_bounds(
        &mut self,
        cells: Vec<(CellCoord, PartitionBounds)>,
        observer: [f64; 2],
    ) -> Result<StreamPlan, String> {
        let mut next = self.clone();
        let observers = StreamInterest::current(&[observer])?;
        let result = next.plan_inner(cells, &observers, &BTreeSet::new())?;
        *self = next;
        Ok(result)
    }

    fn plan_inner(
        &mut self,
        cells: Vec<(CellCoord, PartitionBounds)>,
        observers: &StreamInterest,
        pinned: &BTreeSet<CellCoord>,
    ) -> Result<StreamPlan, String> {
        let mut candidates = Vec::new();
        for (cell, bounds) in cells {
            let retained = self.retains(cell);
            let limit = if retained {
                self.config.unload_distance
            } else {
                self.config.load_distance
            };
            let rank = observers.rank(bounds, limit).or_else(|| {
                pinned
                    .contains(&cell)
                    .then(|| (0, observers.current_distance(bounds)))
            });
            if let Some((tier, distance)) = rank {
                candidates.push((tier, distance, cell));
            }
        }
        candidates.sort_by(|a, b| {
            pinned
                .contains(&b.2)
                .cmp(&pinned.contains(&a.2))
                .then(a.0.cmp(&b.0))
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        let desired: BTreeSet<_> = candidates
            .iter()
            .take(self.config.max_resident)
            .map(|c| c.2)
            .collect();
        let mut plan = StreamPlan::default();
        self.pending.retain(|cell, request| {
            let valid = match request.action {
                StreamAction::Load => desired.contains(cell),
                StreamAction::Unload => !desired.contains(cell),
            };
            if !valid {
                plan.cancelled.push(*request);
            }
            valid
        });
        let unload: Vec<_> = self
            .resident
            .iter()
            .copied()
            .filter(|c| !desired.contains(c) && !self.pending.contains_key(c))
            .collect();
        for cell in unload {
            if self.pending.len() >= self.config.max_in_flight {
                break;
            }
            plan.requests
                .push(self.request(cell, StreamAction::Unload)?);
        }
        let mut loading = self
            .pending
            .values()
            .filter(|r| r.action == StreamAction::Load)
            .count();
        for (_, _, cell) in candidates {
            if self.pending.len() >= self.config.max_in_flight {
                break;
            }
            if !desired.contains(&cell)
                || self.resident.contains(&cell)
                || self.pending.contains_key(&cell)
            {
                continue;
            }
            if self.resident.len().saturating_add(loading) >= self.config.max_resident {
                break;
            }
            plan.requests.push(self.request(cell, StreamAction::Load)?);
            loading += 1;
        }
        Ok(plan)
    }

    /// Returns false for cancelled, duplicate or stale tickets. Failed work can be retried.
    pub fn complete(&mut self, request: StreamRequest, success: bool) -> bool {
        if self.pending.get(&request.cell) != Some(&request) {
            return false;
        }
        self.pending.remove(&request.cell);
        if success {
            match request.action {
                StreamAction::Load => {
                    self.resident.insert(request.cell);
                }
                StreamAction::Unload => {
                    self.resident.remove(&request.cell);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::PartitionBounds;

    #[test]
    fn prediction_prioritizes_current_demand_and_validates_motion() {
        let motion = WorldObserverMotion {
            position: [1., 1.],
            velocity: [10., 0.],
        };
        let prediction = WorldPrediction {
            horizon_seconds: 2.,
            samples: 2,
        };
        let interest = StreamInterest::predicted(&[motion], prediction).unwrap();
        let bounds = |x| PartitionBounds::new([x, 0.], [x + 2., 2.]).unwrap();
        assert_eq!(interest.rank(bounds(0.), 2.), Some((0, 0.)));
        assert_eq!(interest.rank(bounds(20.), 2.), Some((1, 0.)));
        assert_eq!(interest.rank(bounds(-20.), 2.), None);
        assert!(StreamInterest::predicted(
            &[motion],
            WorldPrediction {
                samples: 0,
                ..prediction
            }
        )
        .is_err());
        assert!(StreamInterest::predicted(
            &[WorldObserverMotion {
                velocity: [f64::NAN, 0.],
                ..motion
            }],
            prediction
        )
        .is_err());
        assert!(StreamInterest::predicted(
            &[WorldObserverMotion {
                velocity: [f64::MAX, 0.],
                ..motion
            }],
            prediction
        )
        .is_err());
    }

    #[test]
    fn forecast_cannot_displace_current_demand_or_pins() {
        let current = CellCoord { x: 0, z: 0 };
        let future = CellCoord { x: 2, z: 0 };
        let catalog = WorldCellCatalog::new(
            10.,
            [
                (current, PartitionBounds::new([0., 0.], [2., 2.]).unwrap()),
                (future, PartitionBounds::new([20., 0.], [22., 2.]).unwrap()),
            ]
            .into(),
        )
        .unwrap();
        let interest = StreamInterest::predicted(
            &[WorldObserverMotion {
                position: [1., 1.],
                velocity: [10., 0.],
            }],
            WorldPrediction {
                horizon_seconds: 2.,
                samples: 2,
            },
        )
        .unwrap();
        let nearby = interest.nearby(&catalog, 4.).unwrap();
        let config = StreamConfig {
            load_distance: 2.,
            unload_distance: 4.,
            max_resident: 1,
            max_in_flight: 1,
        };
        let mut stream = WorldStreamer::for_catalog(&catalog, config).unwrap();
        let plan = stream
            .plan_catalog_indexed(
                &catalog,
                &interest,
                &nearby,
                &BTreeSet::new(),
                &BTreeSet::new(),
            )
            .unwrap();
        assert_eq!(plan.requests[0].cell, current);
        let plan = stream
            .plan_catalog_indexed(
                &catalog,
                &interest,
                &nearby,
                &[future].into(),
                &BTreeSet::new(),
            )
            .unwrap();
        assert_eq!(plan.cancelled[0].cell, current);
        assert_eq!(plan.requests[0].cell, future);
    }

    #[test]
    fn indexed_distances_match_linear_for_large_observer_sets() {
        let points: Vec<_> = (0..1500)
            .map(|i| {
                [
                    ((i * 71) % 997) as f64 - 500.,
                    ((i * 137) % 991) as f64 - 500.,
                ]
            })
            .collect();
        let index = ObserverIndex::new(&points).unwrap();
        for i in 0..300 {
            let x = f64::from(i * 13 % 1100) - 550.;
            let z = f64::from(i * 37 % 1100) - 550.;
            let bounds = PartitionBounds::new([x, z], [x + 3., z + 7.]).unwrap();
            let expected = points
                .iter()
                .map(|&p| bounds_distance(bounds, p, p))
                .fold(f64::INFINITY, f64::min);
            assert_eq!(index.distance(bounds), expected);
        }
        assert!(ObserverIndex::new(&[[0., 0.], [f64::INFINITY, 0.]]).is_err());
    }

    #[test]
    #[ignore = "release-mode synthetic observer distance benchmark"]
    fn observer_index_benchmark() {
        use std::{hint::black_box, time::Instant};
        let points: Vec<_> = (0..4000)
            .map(|i| [((i * 71) % 10007) as f64, ((i * 137) % 10009) as f64])
            .collect();
        let bounds: Vec<_> = (0..2000)
            .map(|i| {
                let x = f64::from(i * 13 % 10000);
                let z = f64::from(i * 37 % 10000);
                PartitionBounds::new([x, z], [x + 2., z + 2.]).unwrap()
            })
            .collect();
        let start = Instant::now();
        let index = ObserverIndex::new(&points).unwrap();
        let build = start.elapsed();
        let start = Instant::now();
        let indexed: Vec<_> = bounds
            .iter()
            .map(|&b| black_box(index.distance(b)))
            .collect();
        let indexed_time = start.elapsed();
        let start = Instant::now();
        let linear: Vec<_> = bounds
            .iter()
            .map(|&b| {
                black_box(
                    points
                        .iter()
                        .map(|&p| bounds_distance(b, p, p))
                        .fold(f64::INFINITY, f64::min),
                )
            })
            .collect();
        let linear_time = start.elapsed();
        assert_eq!(indexed, linear);
        eprintln!("4000 observers, 2000 bounds: build {build:?}, indexed {indexed_time:?}, linear {linear_time:?}");
    }

    #[test]
    fn many_observers_and_large_in_flight_budgets_are_supported() {
        let cell = CellCoord { x: 0, z: 0 };
        let catalog = WorldCellCatalog::new(
            10.,
            [(cell, PartitionBounds::new([0., 0.], [2., 2.]).unwrap())].into(),
        )
        .unwrap();
        let mut stream = WorldStreamer::for_catalog(
            &catalog,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 1,
                max_in_flight: 5000,
            },
        )
        .unwrap();
        let observers: Vec<_> = (0..150).map(|i| [f64::from(i) / 100., 1.]).collect();
        let plan = stream.plan_catalog_observers(&catalog, &observers).unwrap();
        assert_eq!(plan.requests.len(), 1);
        assert_eq!(plan.requests[0].cell, cell);
        assert!(stream.complete(plan.requests[0], true));
        assert!(stream
            .plan_catalog_observers(&catalog, &[[f64::NAN, 0.]])
            .is_err());
        assert_eq!(stream.resident().count(), 1);
    }

    #[test]
    fn local_observers_keep_global_cells_across_origin_changes() {
        let cell = CellCoord {
            x: 100_000_000,
            z: -100_000_000,
        };
        let bounds = PartitionBounds::new([1e9 + 1., -1e9 + 1.], [1e9 + 2., -1e9 + 2.]).unwrap();
        let catalog = WorldCellCatalog::new(10., [(cell, bounds)].into()).unwrap();
        let config = StreamConfig {
            load_distance: 2.,
            unload_distance: 4.,
            max_resident: 1,
            max_in_flight: 1,
        };
        let mut stream = WorldStreamer::for_catalog(&catalog, config).unwrap();
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        origin.rebase([1e9, 0., -1e9]).unwrap();
        let local = origin.to_local([1e9 + 1., 7., -1e9 + 1.]).unwrap();
        let plan = stream
            .plan_catalog_local_observers(&catalog, &origin, &[local])
            .unwrap();
        assert_eq!(plan.requests[0].cell, cell);
        let request = plan.requests[0];
        origin.rebase([1e9 + 4096., 0., -1e9]).unwrap();
        let local = origin.to_local([1e9 + 1., 7., -1e9 + 1.]).unwrap();
        assert!(stream
            .plan_catalog_local_observers(&catalog, &origin, &[local])
            .unwrap()
            .requests
            .is_empty());
        assert!(stream
            .plan_catalog_local_observers(&catalog, &origin, &[[f32::NAN, 0., 0.]])
            .is_err());
        assert!(stream.complete(request, true));
        assert_eq!(stream.resident().collect::<Vec<_>>(), vec![cell]);
    }

    #[test]
    fn multiple_observers_share_slots_and_preserve_hysteresis() {
        let cells = [0, 2, 4].map(|x| CellCoord { x, z: 0 });
        let coverage = cells
            .into_iter()
            .map(|c| {
                let x = f64::from(c.x) * 10. + 1.;
                (c, PartitionBounds::new([x, 1.], [x + 1., 2.]).unwrap())
            })
            .collect();
        let catalog = WorldCellCatalog::new(10., coverage).unwrap();
        let mut stream = WorldStreamer::for_catalog(
            &catalog,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 2,
                max_in_flight: 2,
            },
        )
        .unwrap();
        let plan = stream
            .plan_catalog_observers(&catalog, &[[1., 1.], [41., 1.], [1., 1.]])
            .unwrap();
        assert_eq!(plan.requests.len(), 2);
        assert!(plan.requests.iter().all(|r| r.cell != cells[1]));
        for request in plan.requests {
            assert!(stream.complete(request, true));
        }
        assert!(stream
            .plan_catalog_observers(&catalog, &[[5., 1.], [45., 1.]])
            .unwrap()
            .requests
            .is_empty());
        assert!(stream.plan_catalog_observers(&catalog, &[]).is_err());
        assert_eq!(stream.resident().count(), 2);
    }

    #[test]
    fn pinned_cells_take_priority_and_release_to_distance_planning() {
        let cells = [0, 2, 4].map(|x| CellCoord { x, z: 0 });
        let catalog = WorldCellCatalog::new(
            10.,
            cells
                .into_iter()
                .map(|cell| {
                    let x = f64::from(cell.x) * 10. + 1.;
                    (cell, PartitionBounds::new([x, 1.], [x + 1., 2.]).unwrap())
                })
                .collect(),
        )
        .unwrap();
        let mut stream = WorldStreamer::for_catalog(
            &catalog,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 4.,
                max_resident: 2,
                max_in_flight: 2,
            },
        )
        .unwrap();
        let pinned = [cells[2]].into();
        let plan = stream
            .plan_catalog_observers_pinned(&catalog, &[[1., 1.]], &pinned)
            .unwrap();
        assert_eq!(plan.requests.len(), 2);
        assert_eq!(plan.requests[0].cell, cells[2]);
        for request in plan.requests {
            assert!(stream.complete(request, true));
        }
        assert!(stream
            .plan_catalog_observers_pinned(&catalog, &[[21., 1.]], &pinned)
            .unwrap()
            .requests
            .iter()
            .all(|request| request.cell != cells[2]));
        let before: Vec<_> = stream.resident().collect();
        assert!(stream
            .plan_catalog_observers_pinned(
                &catalog,
                &[[1., 1.]],
                &[CellCoord { x: 99, z: 0 }].into()
            )
            .is_err());
        assert!(stream
            .plan_catalog_observers_pinned(&catalog, &[[1., 1.]], &cells.into())
            .is_err());
        assert!(stream
            .plan_catalog_observers_pinned(&catalog, &[[f64::NAN, 1.]], &pinned)
            .is_err());
        assert_eq!(stream.resident().collect::<Vec<_>>(), before);
        let released = stream
            .plan_catalog_observers_pinned(&catalog, &[[1., 1.]], &BTreeSet::new())
            .unwrap();
        assert!(released
            .requests
            .iter()
            .any(|r| r.cell == cells[2] && r.action == StreamAction::Unload));
    }

    #[test]
    fn catalog_streams_owner_when_child_overhang_is_near() {
        let owner = CellCoord { x: -3, z: 0 };
        let coverage = PartitionBounds::new([-29., 1.], [15., 2.]).unwrap();
        let catalog = WorldCellCatalog::new(10., [(owner, coverage)].into()).unwrap();
        let mut streamer = WorldStreamer::for_catalog(
            &catalog,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 5.,
                max_resident: 1,
                max_in_flight: 1,
            },
        )
        .unwrap();
        let plan = streamer.plan_catalog(&catalog, [14., 1.]).unwrap();
        assert_eq!(plan.requests[0].cell, owner);
        assert!(streamer.complete(plan.requests[0], true));
        assert!(streamer
            .plan_catalog(&catalog, [19., 1.])
            .unwrap()
            .requests
            .is_empty());
        assert_eq!(
            streamer.plan_catalog(&catalog, [30., 1.]).unwrap().requests[0].action,
            StreamAction::Unload
        );
    }

    fn setup() -> (WorldPartition, WorldStreamer) {
        let mut p = WorldPartition::new(10.).unwrap();
        for i in 0..4 {
            let x = i as f64 * 10. + 1.;
            p.insert(i + 1, PartitionBounds::new([x, 1.], [x + 1., 2.]).unwrap())
                .unwrap();
        }
        let s = WorldStreamer::new(
            &p,
            StreamConfig {
                load_distance: 2.,
                unload_distance: 8.,
                max_resident: 2,
                max_in_flight: 1,
            },
        )
        .unwrap();
        (p, s)
    }

    #[test]
    fn streaming_limits_hysteresis_and_stale_tickets() {
        let (p, mut s) = setup();
        let first = s.plan(&p, [5., 5.]).unwrap().requests[0];
        assert_eq!(first.action, StreamAction::Load);
        assert!(s.complete(first, true));
        assert!(!s.complete(first, true));
        assert!(s.plan(&p, [15., 5.]).unwrap().requests.len() == 1);
        let plan = s.plan(&p, [35., 5.]).unwrap();
        assert_eq!(plan.cancelled.len(), 1);
        assert!(!s.complete(plan.cancelled[0], true));
        assert_eq!(plan.requests[0].action, StreamAction::Unload);
        let back = s.plan(&p, [5., 5.]).unwrap();
        assert_eq!(back.cancelled, plan.requests);
        assert!(!s.complete(plan.requests[0], true));
        assert_eq!(s.resident().count(), 1);
    }

    #[test]
    fn failed_load_retries_and_invalid_plans_leave_state_unchanged() {
        let (p, mut s) = setup();
        let first = s.plan(&p, [1., 1.]).unwrap().requests[0];
        assert!(s.complete(first, false));
        let retry = s.plan(&p, [1., 1.]).unwrap().requests[0];
        assert_ne!(first.ticket, retry.ticket);
        let snapshot = s.clone();
        assert!(s.plan(&p, [f64::NAN, 0.]).is_err());
        assert_eq!(s.pending, snapshot.pending);
        assert_eq!(s.next_ticket, snapshot.next_ticket);
    }
}
