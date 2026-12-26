/// Fixed-step scheduling with bounded catch-up work.
#[derive(Clone, Debug)]
pub struct FixedClock {
    step: f64,
    max_steps: u32,
    accumulator: f64,
    tick: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepPlan {
    pub steps: u32,
    pub step_seconds: f64,
    pub alpha: f64,
    pub dropped_seconds: f64,
}

impl StepPlan {
    /// Time actually simulated, excluding discarded catch-up and the render remainder.
    pub fn simulated_seconds(self) -> f64 {
        f64::from(self.steps) * self.step_seconds
    }
}

impl FixedClock {
    /// Restore a committed simulation tick at a frame boundary.
    pub(crate) fn restore_tick(&mut self, tick: u64) {
        self.tick = tick;
        self.accumulator = 0.;
    }

    pub fn new(hz: f64, max_steps: u32) -> Result<Self, String> {
        if !(1. ..=1000.).contains(&hz) || !(1..=1000).contains(&max_steps) {
            return Err("Invalid fixed clock rate or catch-up limit".into());
        }
        Ok(Self {
            step: 1. / hz,
            max_steps,
            accumulator: 0.,
            tick: 0,
        })
    }

    pub fn reset(&mut self) {
        self.accumulator = 0.;
        self.tick = 0;
    }

    /// Number of fixed steps issued since construction or reset.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Excess whole steps are discarded, retaining the fractional interpolation time.
    pub fn advance(&mut self, elapsed: f64) -> Result<StepPlan, String> {
        if !elapsed.is_finite() || elapsed < 0. || elapsed > 1_000_000. {
            return Err("Invalid frame time".into());
        }
        let total = self.accumulator + elapsed;
        let whole = (total / self.step + 1e-10).floor();
        let steps = whole.min(f64::from(self.max_steps)) as u32;
        let tick = self
            .tick
            .checked_add(u64::from(steps))
            .ok_or("Fixed clock tick overflow")?;
        self.accumulator = (total - whole * self.step).clamp(0., self.step);
        self.tick = tick;
        Ok(StepPlan {
            steps,
            step_seconds: self.step,
            alpha: self.accumulator / self.step,
            dropped_seconds: (whole - f64::from(steps)) * self.step,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulated_seconds_excludes_remainder_and_dropped_time() {
        let mut clock = FixedClock::new(60., 4).unwrap();
        assert_eq!(clock.advance(1. / 120.).unwrap().simulated_seconds(), 0.);
        let plan = clock.advance(0.2).unwrap();
        assert_eq!(plan.steps, 4);
        assert!((plan.simulated_seconds() - 4. / 60.).abs() < 1e-10);
        assert!(plan.dropped_seconds > 0.);
    }

    #[test]
    fn fixed_clock_is_frame_rate_independent_and_bounds_catchup() {
        let mut clock = FixedClock::new(60., 4).unwrap();
        let steps: u32 = (0..120)
            .map(|_| clock.advance(1. / 120.).unwrap().steps)
            .sum();
        assert_eq!(steps, 60);
        assert_eq!(clock.tick(), 60);
        let plan = clock.advance(0.205).unwrap();
        assert_eq!(plan.steps, 4);
        assert_eq!(clock.tick(), 64);
        assert!((plan.dropped_seconds - 8. / 60.).abs() < 1e-8);
        assert!((plan.alpha - 0.3).abs() < 1e-8);
        assert!(clock.advance(f64::NAN).is_err());
        clock.reset();
        assert_eq!(clock.tick(), 0);
        assert_eq!(clock.advance(0.).unwrap().alpha, 0.);
    }

    #[test]
    fn invalid_frame_times_leave_clock_state_unchanged() {
        let mut clock = FixedClock::new(60., 4).unwrap();
        clock.advance(0.007).unwrap();
        let before = clock.clone();
        for elapsed in [f64::NAN, f64::INFINITY, -0.001, 1_000_001.] {
            assert!(clock.advance(elapsed).is_err());
            assert_eq!(clock.tick, before.tick);
            assert_eq!(clock.accumulator, before.accumulator);
        }
        assert_eq!(
            clock.advance(0.01).unwrap(),
            before.clone().advance(0.01).unwrap()
        );
    }

    #[test]
    fn tick_overflow_does_not_consume_time_or_change_tick() {
        let mut clock = FixedClock::new(60., 4).unwrap();
        clock.tick = u64::MAX;
        clock.advance(0.003).unwrap();
        let remainder = clock.accumulator;
        assert!(clock.advance(1. / 60.).is_err());
        assert_eq!(clock.tick, u64::MAX);
        assert_eq!(clock.accumulator, remainder);
    }
}
