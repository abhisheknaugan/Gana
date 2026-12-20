//! Conservative hierarchical depth for standard, forward depth (near 0, far 1).
//! Depth must come from the same view and frame as the queried bounds.

#[derive(Clone, Debug)]
struct Level {
    width: usize,
    height: usize,
    depth: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct DepthPyramid {
    levels: Vec<Level>,
}

/// Pixel rectangle with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug)]
pub struct ScreenBounds {
    pub min: [usize; 2],
    pub max: [usize; 2],
    /// Conservative nearest depth of the entire projected object.
    pub nearest: f32,
}

impl DepthPyramid {
    /// Build max-depth levels. Clear pixels should contain 1.0.
    pub fn new(width: usize, height: usize, depth: &[f32]) -> Option<Self> {
        let count = width.checked_mul(height)?;
        if width == 0
            || height == 0
            || count > 16_777_216
            || depth.len() != count
            || depth
                .iter()
                .any(|d| !d.is_finite() || !(0.0..=1.0).contains(d))
        {
            return None;
        }
        let mut levels = vec![Level {
            width,
            height,
            depth: depth.to_vec(),
        }];
        while levels.last()?.width > 1 || levels.last()?.height > 1 {
            let src = levels.last()?;
            let width = src.width.div_ceil(2);
            let height = src.height.div_ceil(2);
            let mut depth = Vec::with_capacity(width * height);
            for y in 0..height {
                for x in 0..width {
                    let mut farthest = 0.0_f32;
                    for sy in y * 2..(y * 2 + 2).min(src.height) {
                        for sx in x * 2..(x * 2 + 2).min(src.width) {
                            farthest = farthest.max(src.depth[sy * src.width + sx]);
                        }
                    }
                    depth.push(farthest);
                }
            }
            levels.push(Level {
                width,
                height,
                depth,
            });
        }
        Some(Self { levels })
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Returns true only when every covered depth sample is strictly nearer.
    /// Invalid, off-screen and partially off-screen bounds remain visible.
    pub fn occluded(&self, bounds: ScreenBounds, bias: f32) -> bool {
        let base = &self.levels[0];
        if bounds.min[0] >= bounds.max[0]
            || bounds.min[1] >= bounds.max[1]
            || bounds.max[0] > base.width
            || bounds.max[1] > base.height
            || !bounds.nearest.is_finite()
            || !(0.0..=1.0).contains(&bounds.nearest)
            || !bias.is_finite()
            || bias < 0.0
        {
            return false;
        }
        let mut lo = bounds.min;
        let mut hi = [bounds.max[0] - 1, bounds.max[1] - 1];
        let mut level = 0;
        while (hi[0] - lo[0] > 1 || hi[1] - lo[1] > 1) && level + 1 < self.levels.len() {
            lo = [lo[0] / 2, lo[1] / 2];
            hi = [hi[0] / 2, hi[1] / 2];
            level += 1;
        }
        let mip = &self.levels[level];
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if bounds.nearest <= mip.depth[y * mip.width + x] + bias {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_dimensions_and_clear_pixels_are_conservative() {
        let mut depth = vec![0.2; 15];
        depth[14] = 1.0;
        let pyramid = DepthPyramid::new(5, 3, &depth).unwrap();
        assert_eq!(pyramid.level_count(), 4);
        assert!(pyramid.occluded(
            ScreenBounds {
                min: [0, 0],
                max: [2, 2],
                nearest: 0.8
            },
            0.01
        ));
        assert!(!pyramid.occluded(
            ScreenBounds {
                min: [0, 0],
                max: [5, 3],
                nearest: 0.8
            },
            0.01
        ));
    }

    #[test]
    fn invalid_inputs_never_cull() {
        assert!(DepthPyramid::new(0, 1, &[]).is_none());
        assert!(DepthPyramid::new(1, 1, &[f32::NAN]).is_none());
        let p = DepthPyramid::new(1, 1, &[0.5]).unwrap();
        let b = ScreenBounds {
            min: [0, 0],
            max: [1, 1],
            nearest: 0.51,
        };
        assert!(!p.occluded(b, 0.02));
        assert!(!p.occluded(b, -1.0));
        assert!(!p.occluded(ScreenBounds { max: [2, 1], ..b }, 0.0));
    }

    #[test]
    fn hierarchy_never_culls_a_visible_pixel() {
        let depth: Vec<_> = (0..63).map(|i| ((i * 17 + 3) % 29) as f32 / 28.0).collect();
        let p = DepthPyramid::new(9, 7, &depth).unwrap();
        for y in 0..7 {
            for x in 0..9 {
                for yy in y + 1..=7 {
                    for xx in x + 1..=9 {
                        let b = ScreenBounds {
                            min: [x, y],
                            max: [xx, yy],
                            nearest: 0.75,
                        };
                        if p.occluded(b, 0.01) {
                            for row in y..yy {
                                for col in x..xx {
                                    assert!(depth[row * 9 + col] + 0.01 < b.nearest);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
