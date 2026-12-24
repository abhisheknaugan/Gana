/// A double-precision world origin for rendering and simulation in local f32 coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldOrigin {
    position: [f64; 3],
    grid: f64,
    threshold: f64,
}

impl WorldOrigin {
    pub fn new(grid: f64, threshold: f64) -> Result<Self, String> {
        if !grid.is_finite() || grid <= 0. || !threshold.is_finite() || threshold < grid {
            return Err("Invalid world origin grid or threshold".into());
        }
        Ok(Self {
            position: [0.; 3],
            grid,
            threshold,
        })
    }

    pub fn position(self) -> [f64; 3] {
        self.position
    }

    /// Convert a world position to a position relative to the current origin.
    pub fn to_local(self, world: [f64; 3]) -> Result<[f32; 3], String> {
        let local = std::array::from_fn(|i| (world[i] - self.position[i]) as f32);
        if !world.iter().all(|v| v.is_finite()) || !local.iter().all(|v| v.is_finite()) {
            return Err("World position is outside the local coordinate range".into());
        }
        Ok(local)
    }

    pub fn to_world(self, local: [f32; 3]) -> Result<[f64; 3], String> {
        let world = std::array::from_fn(|i| self.position[i] + f64::from(local[i]));
        if !world.iter().all(|v| v.is_finite()) {
            return Err("Invalid local position".into());
        }
        Ok(world)
    }

    /// Snap the origin to the grid when the observer crosses the threshold.
    /// Subtract the returned shift from existing local positions.
    pub fn rebase(&mut self, observer: [f64; 3]) -> Result<Option<[f64; 3]>, String> {
        if !observer.iter().all(|v| v.is_finite()) {
            return Err("Invalid world observer".into());
        }
        let delta = std::array::from_fn::<_, 3, _>(|i| observer[i] - self.position[i]);
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("World origin shift overflowed".into());
        }
        if delta.iter().all(|v| v.abs() <= self.threshold) {
            return Ok(None);
        }
        let next = std::array::from_fn(|i| (observer[i] / self.grid).round() * self.grid);
        let shift = std::array::from_fn(|i| next[i] - self.position[i]);
        if !next.iter().chain(&shift).all(|v| v.is_finite()) {
            return Err("World origin shift overflowed".into());
        }
        self.position = next;
        Ok(Some(shift))
    }

    /// Rebase only when the shift is exactly representable in local f32
    /// coordinates. On failure the origin is unchanged.
    pub fn rebase_exact(&mut self, observer: [f64; 3]) -> Result<Option<[f32; 3]>, String> {
        let mut next = *self;
        let Some(shift) = next.rebase(observer)? else {
            return Ok(None);
        };
        let local = shift.map(|v| v as f32);
        if (0..3).any(|i| f64::from(local[i]) != shift[i]) {
            return Err("World origin shift is not representable in local coordinates".into());
        }
        *self = next;
        Ok(Some(local))
    }

    /// Rebase using an observer measured in the current local frame.
    pub fn rebase_local(&mut self, observer: [f32; 3]) -> Result<Option<[f32; 3]>, String> {
        self.rebase_exact(self.to_world(observer)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_local_rebase_is_atomic_and_preserves_world_positions() {
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let observer = [5000., 3., -5000.];
        let world = origin.to_world(observer).unwrap();
        let shift = origin.rebase_local(observer).unwrap().unwrap();
        let shifted = std::array::from_fn(|i| observer[i] - shift[i]);
        assert_eq!(origin.to_world(shifted).unwrap(), world);
        assert_eq!(origin.rebase_local(shifted).unwrap(), None);
        let mut fractional = WorldOrigin::new(0.1, 1.).unwrap();
        let before = fractional;
        assert!(fractional.rebase_exact([2.1, 0., 0.]).is_err());
        assert_eq!(fractional, before);
        assert!(fractional.rebase_local([f32::NAN, 0., 0.]).is_err());
        assert_eq!(fractional, before);
    }

    #[test]
    fn rebasing_preserves_small_offsets_at_large_world_coordinates() {
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let observer = [1_000_000_000.25, -1_000_000_000.5, 3.];
        let shift = origin.rebase(observer).unwrap().unwrap();
        assert_eq!(shift, origin.position());
        let local = origin.to_local(observer).unwrap();
        assert!(local[0].abs() < 1024.);
        assert_eq!(origin.to_world(local).unwrap(), observer);
        assert_eq!(origin.rebase(observer).unwrap(), None);
        let previous = origin.position();
        let shift = origin
            .rebase([observer[0] + 5000., observer[1], 3.])
            .unwrap()
            .unwrap();
        assert_eq!(origin.position()[0] - previous[0], shift[0]);
    }

    #[test]
    fn invalid_origin_inputs_do_not_change_the_frame() {
        assert!(WorldOrigin::new(0., 1.).is_err());
        assert!(WorldOrigin::new(2., 1.).is_err());
        let mut origin = WorldOrigin::new(10., 20.).unwrap();
        assert!(origin.rebase([f64::NAN, 0., 0.]).is_err());
        assert!(origin.to_local([f64::MAX, 0., 0.]).is_err());
        assert!(origin.to_world([f32::INFINITY, 0., 0.]).is_err());
        assert_eq!(origin.position(), [0.; 3]);
    }
}
