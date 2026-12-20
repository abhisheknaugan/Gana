use super::HeightField;
use std::sync::Arc;

impl HeightField {
    /// Grade a corridor along local-space points, with a smooth shoulder outside its half width.
    pub fn grade_path(
        &mut self,
        points: &[[f32; 3]],
        half_width: f32,
        shoulder: f32,
    ) -> Result<Option<[[usize; 2]; 2]>, String> {
        if !(2..=64).contains(&points.len())
            || !(0.1..=1000.).contains(&half_width)
            || !(0. ..=1000.).contains(&shoulder)
            || points.iter().any(|p| {
                !p.iter().all(|v| v.is_finite())
                    || p[1].abs() > 10000.
                    || self.surface_at(p[0], p[2]).is_none()
            })
            || points
                .windows(2)
                .any(|p| (p[0][0] - p[1][0]).hypot(p[0][2] - p[1][2]) < 0.01)
        {
            return Err("Invalid terrain path points or width".into());
        }
        let mut heights = self.heights.to_vec();
        let mut bounds: Option<[[usize; 2]; 2]> = None;
        for z in 0..self.depth {
            for x in 0..self.width {
                let p = self.grid_position(x, z);
                let mut distance = f32::INFINITY;
                let mut target = p[1];
                for pair in points.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
                    let t = (((p[0] - a[0]) * dx + (p[2] - a[2]) * dz) / (dx * dx + dz * dz))
                        .clamp(0., 1.);
                    let d = (p[0] - (a[0] + t * dx)).hypot(p[2] - (a[2] + t * dz));
                    if d < distance {
                        distance = d;
                        target = a[1] + t * (b[1] - a[1]);
                    }
                }
                if distance >= half_width + shoulder && distance > half_width {
                    continue;
                }
                let weight = if distance <= half_width || shoulder == 0. {
                    1.
                } else {
                    let t = 1. - (distance - half_width) / shoulder;
                    t * t * (3. - 2. * t)
                };
                let i = z * self.width + x;
                let height = p[1] + (target - p[1]) * weight;
                if (height - p[1]).abs() < 0.000001 {
                    continue;
                }
                heights[i] = height;
                let b = bounds.get_or_insert([[x, z], [x, z]]);
                b[0][0] = b[0][0].min(x);
                b[0][1] = b[0][1].min(z);
                b[1][0] = b[1][0].max(x);
                b[1][1] = b[1][1].max(z);
            }
        }
        if bounds.is_some() {
            self.heights = Arc::from(heights);
        }
        Ok(bounds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graded_paths_interpolate_height_and_blend_shoulders() {
        let mut field = HeightField::new(9, 9, 1., vec![0.; 81]).unwrap();
        let points = [[-3., 2., 0.], [3., 4., 0.]];
        let bounds = field.grade_path(&points, 1., 2.).unwrap().unwrap();
        assert!(bounds[0][1] < 4 && bounds[1][1] > 4);
        assert!((field.sample(0., 0.).unwrap() - 3.).abs() < 0.001);
        assert!((field.sample(0., 2.).unwrap() - 1.5).abs() < 0.001);
        assert_eq!(field.sample(0., 4.), Some(0.));
        let before = field.clone();
        assert!(field.grade_path(&[points[0], points[0]], 1., 1.).is_err());
        assert_eq!(field, before);
    }
}
