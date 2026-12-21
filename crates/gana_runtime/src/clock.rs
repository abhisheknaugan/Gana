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

impl FixedClock {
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
}
