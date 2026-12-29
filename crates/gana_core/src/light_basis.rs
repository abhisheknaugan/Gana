//! Shared orthonormal frame for directional shadow projections.

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 1e-6).then(|| v.map(|x| x / length))
}

/// Return right, up and depth axes for an orthographic directional shadow.
/// The Z reference keeps the usual solar arc through the vertical axis stable.
/// A fallback is needed close to the Z poles.
pub fn directional_light_basis(direction: [f32; 3]) -> Option<[[f32; 3]; 3]> {
    let direction = unit(direction)?;
    let reference = if direction[2].abs() > 0.9999 {
        [1., 0., 0.]
    } else {
        [0., 0., 1.]
    };
    let right = unit(cross(reference, direction))?;
    Some([right, cross(direction, right), direction.map(|v| -v)])
}

/// A temporally transported shadow frame. Keep one per moving light.
/// Transport avoids reference-axis switches as the direction crosses a pole.
#[derive(Clone, Copy, Debug, Default)]
pub struct DirectionalLightFrame {
    axes: Option<[[f32; 3]; 3]>,
    last_direction: Option<[f32; 3]>,
}

impl DirectionalLightFrame {
    /// Advance along the shortest rotation. Invalid input leaves the frame intact.
    pub fn update(&mut self, direction: [f32; 3]) -> Option<[[f32; 3]; 3]> {
        if self.last_direction == Some(direction) {
            return self.axes;
        }
        let input = direction;
        let direction = unit(direction)?;
        let axes = if let Some([right, _, depth]) = self.axes {
            let old = depth.map(|v| -v);
            let cosine = dot(old, direction).clamp(-1., 1.);
            let right = if cosine > -0.9999 {
                let factor = dot(right, direction) / (1. + cosine);
                std::array::from_fn(|i| right[i] - factor * (old[i] + direction[i]))
            } else {
                // An abrupt reversal has no unique shortest rotation. Preserve roll.
                let projection = dot(right, direction);
                std::array::from_fn(|i| right[i] - projection * direction[i])
            };
            if let Some(right) = unit(right) {
                [right, cross(direction, right), direction.map(|v| -v)]
            } else {
                directional_light_basis(direction)?
            }
        } else {
            directional_light_basis(direction)?
        };
        self.axes = Some(axes);
        self.last_direction = Some(input);
        Some(axes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solar_arc_is_stable_through_vertical_and_old_switch() {
        let mut previous: Option<[[f32; 3]; 3]> = None;
        for step in 0..=720 {
            let angle = step as f32 * std::f32::consts::TAU / 720.;
            let basis = directional_light_basis([angle.cos(), angle.sin(), 0.]).unwrap();
            for i in 0..3 {
                assert!((dot(basis[i], basis[i]) - 1.).abs() < 0.00001);
                for j in 0..i {
                    assert!(dot(basis[i], basis[j]).abs() < 0.00001);
                }
            }
            if let Some(prev) = previous {
                assert!(dot(prev[0], basis[0]) > 0.9999);
            }
            previous = Some(basis);
        }
    }

    #[test]
    fn poles_and_invalid_directions_are_handled() {
        for direction in [[0., 0., 1.], [0., 0., -1.]] {
            assert!(directional_light_basis(direction)
                .unwrap()
                .iter()
                .flatten()
                .all(|v| v.is_finite()));
        }
        assert!(directional_light_basis([0.; 3]).is_none());
        assert!(directional_light_basis([f32::NAN, 1., 0.]).is_none());
    }

    #[test]
    fn transported_frame_crosses_both_reference_poles_without_roll_jumps() {
        let mut frame = DirectionalLightFrame::default();
        let mut previous: Option<[[f32; 3]; 3]> = None;
        for step in 0..=7200 {
            let angle = step as f32 * std::f32::consts::TAU / 7200.;
            let axes = frame.update([angle.sin(), 0., angle.cos()]).unwrap();
            for i in 0..3 {
                assert!((dot(axes[i], axes[i]) - 1.).abs() < 0.00001);
                for j in 0..i {
                    assert!(dot(axes[i], axes[j]).abs() < 0.00001);
                }
            }
            if let Some(prev) = previous {
                assert!(dot(prev[0], axes[0]) > 0.9999);
            }
            previous = Some(axes);
        }
        assert!(frame.update([f32::NAN; 3]).is_none());
        let after = frame.update([0., 0., -1.]).unwrap();
        assert!(after.iter().flatten().all(|v| v.is_finite()));
    }
}
