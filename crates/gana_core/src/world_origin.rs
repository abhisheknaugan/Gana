/// A double-precision world origin for rendering and simulation in local f32 coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldOrigin {
    position: [f64; 3],
    grid: f64,
    threshold: f64,
}

impl WorldOrigin {
    /// Encode the local frame and its rebasing policy without losing precision.
    pub fn encode_checkpoint(self) -> String {
        let [x, y, z] = self.position;
        format!(
            "gana-world-origin 1\n{} {} {} {} {}\n",
            x.to_bits(),
            y.to_bits(),
            z.to_bits(),
            self.grid.to_bits(),
            self.threshold.to_bits()
        )
    }

    /// Decode a finite, grid-aligned origin and validate its rebasing policy.
    pub fn decode_checkpoint(text: &str) -> Result<Self, String> {
        if text.len() > 256 {
            return Err("World origin checkpoint is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-world-origin 1") {
            return Err("Unsupported world origin checkpoint".into());
        }
        let fields: Vec<_> = lines
            .next()
            .ok_or("Missing world origin")?
            .split_whitespace()
            .collect();
        let [x, y, z, grid, threshold] = fields.as_slice() else {
            return Err("Invalid world origin".into());
        };
        if lines.next().is_some() {
            return Err("Unexpected world origin data".into());
        }
        let number = |s: &str| -> Result<f64, String> {
            let value = f64::from_bits(s.parse().map_err(|_| "Invalid world origin number")?);
            if !value.is_finite() {
                return Err("Invalid world origin number".into());
            }
            Ok(value)
        };
        let mut origin = Self::new(number(grid)?, number(threshold)?)?;
        let position = [number(x)?, number(y)?, number(z)?];
        if position
            .iter()
            .any(|&v| (v / origin.grid).round() * origin.grid != v)
        {
            return Err("World origin is not aligned to its grid".into());
        }
        origin.position = position;
        Ok(origin)
    }

    /// Return the exact local shift required to enter another frame with the
    /// same rebasing policy. The caller must shift all local state before
    /// replacing its origin with the target.
    pub fn delta_to(self, target: Self) -> Result<[f32; 3], String> {
        if self.grid != target.grid || self.threshold != target.threshold {
            return Err("World origin policy differs".into());
        }
        let delta = std::array::from_fn(|i| target.position[i] - self.position[i]);
        let local = delta.map(|v| v as f32);
        if (0..3).any(|i| {
            !local[i].is_finite()
                || f64::from(local[i]) != delta[i]
                || self.position[i] + delta[i] != target.position[i]
        }) {
            return Err("World origin shift is not representable in local coordinates".into());
        }
        Ok(local)
    }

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

    /// Convert horizontal world bounds to local XZ, rounding outward so
    /// float conversion cannot shrink a conservative culling bound.
    pub fn local_xz_bounds(self, bounds: crate::PartitionBounds) -> Result<[[f32; 2]; 2], String> {
        crate::PartitionBounds::new(bounds.min, bounds.max)?;
        let mut result = [[0.; 2]; 2];
        for (axis, origin) in [self.position[0], self.position[2]].into_iter().enumerate() {
            let low = bounds.min[axis] - origin;
            let high = bounds.max[axis] - origin;
            let mut a = low as f32;
            let mut b = high as f32;
            if !a.is_finite() || !b.is_finite() {
                return Err("World bounds exceed local coordinate range".into());
            }
            if f64::from(a) > low {
                a = a.next_down();
            }
            if f64::from(b) < high {
                b = b.next_up();
            }
            if !a.is_finite() || !b.is_finite() {
                return Err("World bounds exceed local coordinate range".into());
            }
            result[0][axis] = a;
            result[1][axis] = b;
        }
        Ok(result)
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
    fn checkpoint_round_trip_validates_policy_alignment_and_exact_shift() {
        let zero = WorldOrigin::new(1024., 2048.).unwrap();
        let mut origin = zero;
        origin
            .rebase_exact([1_000_000_000., -5000., 7000.])
            .unwrap();
        let encoded = origin.encode_checkpoint();
        assert_eq!(WorldOrigin::decode_checkpoint(&encoded).unwrap(), origin);
        assert_eq!(
            zero.delta_to(origin).unwrap(),
            origin.position().map(|v| v as f32)
        );
        assert!(zero
            .delta_to(WorldOrigin::new(512., 2048.).unwrap())
            .is_err());
        assert!(WorldOrigin::decode_checkpoint("gana-world-origin 2\n").is_err());
        let invalid = format!(
            "gana-world-origin 1\n{} 0 0 {} {}\n",
            1f64.to_bits(),
            1024f64.to_bits(),
            2048f64.to_bits()
        );
        assert!(WorldOrigin::decode_checkpoint(&invalid).is_err());
        let mut far = WorldOrigin::new(1., 2.).unwrap();
        far.rebase([16_777_217., 0., 0.]).unwrap();
        let nearer = WorldOrigin::new(1., 2.).unwrap();
        assert!(far.delta_to(nearer).is_err());
    }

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
    fn local_bounds_round_outward_after_rebasing() {
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        origin.rebase([1e9, 0., -1e9]).unwrap();
        let bounds =
            crate::PartitionBounds::new([1e9 + 0.1, -1e9 - 0.3], [1e9 + 0.3, -1e9 - 0.1]).unwrap();
        let local = origin.local_xz_bounds(bounds).unwrap();
        for (i, base) in [origin.position()[0], origin.position()[2]]
            .into_iter()
            .enumerate()
        {
            assert!(f64::from(local[0][i]) <= bounds.min[i] - base);
            assert!(f64::from(local[1][i]) >= bounds.max[i] - base);
        }
        assert!(origin
            .local_xz_bounds(crate::PartitionBounds {
                min: [1., 0.],
                max: [0., 1.]
            })
            .is_err());
        assert!(origin
            .local_xz_bounds(crate::PartitionBounds {
                min: [0.; 2],
                max: [f64::MAX; 2]
            })
            .is_err());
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
