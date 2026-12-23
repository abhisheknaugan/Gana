use std::collections::BTreeMap;

/// Distance-based scheduling for explicitly scalable simulation tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulationTier {
    Full,
    Reduced,
    Distant,
    Sleeping,
}

impl SimulationTier {
    fn index(self) -> usize {
        match self {
            Self::Full => 0,
            Self::Reduced => 1,
            Self::Distant => 2,
            Self::Sleeping => 3,
        }
    }

    fn from_index(index: usize) -> Self {
        [Self::Full, Self::Reduced, Self::Distant, Self::Sleeping][index]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimulationLodConfig {
    /// Distances for entering each more active tier.
    pub enter: [f64; 3],
    /// Distances for leaving each more active tier.
    pub exit: [f64; 3],
    /// Fixed ticks between updates for Full, Reduced and Distant.
    pub intervals: [u32; 3],
    pub max_updates: usize,
}

impl Default for SimulationLodConfig {
    fn default() -> Self {
        Self {
            enter: [40., 120., 300.],
            exit: [50., 140., 330.],
            intervals: [1, 4, 16],
            max_updates: 256,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimulationStep {
    pub id: u64,
    pub tier: SimulationTier,
    /// Fixed ticks since the previous scheduled update or activation.
    pub elapsed_ticks: u64,
}

#[derive(Clone, Debug)]
struct Entry {
    position: [f64; 2],
    tier: SimulationTier,
    due: u64,
    activated: u64,
    last_run: Option<u64>,
}

/// A deterministic scheduler for opt-in AI, ambience and other tolerant work.
/// The caller executes each returned step once on the same fixed tick.
#[derive(Clone)]
pub struct SimulationLod {
    config: SimulationLodConfig,
    tick: u64,
    entries: BTreeMap<u64, Entry>,
}

impl SimulationLod {
    pub fn new(config: SimulationLodConfig) -> Result<Self, String> {
        if (0..3).any(|i| {
            !config.enter[i].is_finite()
                || !config.exit[i].is_finite()
                || config.enter[i] < 0.
                || config.exit[i] < config.enter[i]
                || (i > 0
                    && (config.enter[i] <= config.enter[i - 1]
                        || config.exit[i] <= config.exit[i - 1]))
                || config.intervals[i] == 0
        }) || config.max_updates == 0
        {
            return Err("Invalid simulation distance limits or update budget".into());
        }
        Ok(Self {
            config,
            tick: 0,
            entries: BTreeMap::new(),
        })
    }

    pub fn insert(&mut self, id: u64, position: [f64; 2]) -> Result<(), String> {
        if id == 0 || !position.iter().all(|v| v.is_finite()) || self.entries.contains_key(&id) {
            return Err("Invalid or duplicate simulation entity".into());
        }
        self.entries.insert(
            id,
            Entry {
                position,
                tier: SimulationTier::Sleeping,
                due: 0,
                activated: 0,
                last_run: None,
            },
        );
        Ok(())
    }

    pub fn move_entity(&mut self, id: u64, position: [f64; 2]) -> Result<(), String> {
        if !position.iter().all(|v| v.is_finite()) {
            return Err("Invalid simulation position".into());
        }
        self.entries
            .get_mut(&id)
            .ok_or("Unknown simulation entity")?
            .position = position;
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.entries.remove(&id).is_some()
    }

    pub fn tier(&self, id: u64) -> Option<SimulationTier> {
        self.entries.get(&id).map(|entry| entry.tier)
    }

    /// Advance exactly one fixed tick. Oldest due work wins ties by entity ID.
    pub fn advance(&mut self, observer: [f64; 2]) -> Result<Vec<SimulationStep>, String> {
        if !observer.iter().all(|v| v.is_finite()) {
            return Err("Invalid simulation observer".into());
        }
        let tick = self.tick.checked_add(1).ok_or("Simulation tick overflow")?;
        self.tick = tick;
        let mut due = Vec::new();
        for (&id, entry) in &mut self.entries {
            let distance = (entry.position[0] - observer[0]).hypot(entry.position[1] - observer[1]);
            let old = entry.tier.index();
            let mut tier = old;
            while tier < 3 && distance > self.config.exit[tier] {
                tier += 1;
            }
            while tier > 0 && distance <= self.config.enter[tier - 1] {
                tier -= 1;
            }
            if tier != old {
                entry.tier = SimulationTier::from_index(tier);
                entry.due = tick;
                if old == 3 || tier == 3 {
                    entry.last_run = None;
                    entry.activated = tick;
                }
            }
            if tier < 3 && entry.due <= tick {
                due.push((entry.due, id));
            }
        }
        due.sort_unstable();
        let mut steps = Vec::new();
        for (_, id) in due.into_iter().take(self.config.max_updates) {
            let entry = self.entries.get_mut(&id).expect("scheduled entity exists");
            let elapsed_ticks = entry
                .last_run
                .map_or(tick - entry.activated + 1, |last| tick - last);
            steps.push(SimulationStep {
                id,
                tier: entry.tier,
                elapsed_ticks,
            });
            entry.last_run = Some(tick);
            entry.due = tick.saturating_add(u64::from(self.config.intervals[entry.tier.index()]));
        }
        Ok(steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(max_updates: usize) -> SimulationLodConfig {
        SimulationLodConfig {
            enter: [10., 20., 30.],
            exit: [12., 22., 32.],
            intervals: [1, 4, 8],
            max_updates,
        }
    }

    #[test]
    fn hysteresis_and_waking_preserve_fixed_tick_elapsed() {
        let mut lod = SimulationLod::new(config(4)).unwrap();
        lod.insert(1, [0., 0.]).unwrap();
        assert_eq!(lod.advance([0., 0.]).unwrap()[0].tier, SimulationTier::Full);
        lod.advance([11., 0.]).unwrap();
        assert_eq!(lod.tier(1), Some(SimulationTier::Full));
        let step = lod.advance([13., 0.]).unwrap();
        assert_eq!(step[0].tier, SimulationTier::Reduced);
        for _ in 0..3 {
            assert!(lod.advance([13., 0.]).unwrap().is_empty());
        }
        assert_eq!(lod.advance([13., 0.]).unwrap()[0].elapsed_ticks, 4);
        assert!(lod.advance([40., 0.]).unwrap().is_empty());
        assert_eq!(lod.tier(1), Some(SimulationTier::Sleeping));
        assert!(lod.advance([31., 0.]).unwrap().is_empty());
        let wake = lod.advance([19., 0.]).unwrap();
        assert_eq!(wake[0].tier, SimulationTier::Reduced);
        assert_eq!(wake[0].elapsed_ticks, 1);
    }

    #[test]
    fn budget_is_fair_and_invalid_inputs_leave_state_unchanged() {
        let mut lod = SimulationLod::new(config(1)).unwrap();
        for id in 1..=3 {
            lod.insert(id, [0., 0.]).unwrap();
        }
        assert!(lod.insert(1, [0., 0.]).is_err());
        assert!(lod.advance([f64::NAN, 0.]).is_err());
        assert!(lod.move_entity(1, [0., f64::INFINITY]).is_err());
        let ids: Vec<_> = (0..6)
            .map(|_| lod.advance([0., 0.]).unwrap()[0].id)
            .collect();
        assert_eq!(ids, [1, 2, 3, 1, 2, 3]);
        assert!(lod.remove(2));
        assert!(!lod.remove(2));
        assert!(SimulationLod::new(config(0)).is_err());
    }
}
