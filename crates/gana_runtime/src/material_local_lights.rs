//! Bounded local light uniforms for runtime material rendering.
use crate::MAX_SELECTED_LIGHTS;
use gana_core::{PointLight, SpotLight};

/// Validated lights packed into the material shader's uniform layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialLocalLights {
    pub(crate) points: usize,
    pub(crate) spots: usize,
    pub(crate) point_position: [[f32; 4]; MAX_SELECTED_LIGHTS],
    pub(crate) point_color: [[f32; 4]; MAX_SELECTED_LIGHTS],
    pub(crate) spot_position: [[f32; 4]; MAX_SELECTED_LIGHTS],
    pub(crate) spot_color: [[f32; 4]; MAX_SELECTED_LIGHTS],
    pub(crate) spot_direction: [[f32; 4]; MAX_SELECTED_LIGHTS],
    pub(crate) spot_cone: [[f32; 4]; MAX_SELECTED_LIGHTS],
}

impl MaterialLocalLights {
    /// Inputs are already selected for the current view.
    pub fn new(points: &[PointLight], spots: &[SpotLight]) -> Result<Self, String> {
        if points.len() > MAX_SELECTED_LIGHTS || spots.len() > MAX_SELECTED_LIGHTS {
            return Err("Too many material local lights".into());
        }
        let mut out = Self::default();
        for (i, light) in points.iter().copied().enumerate() {
            light.validate()?;
            out.point_position[i] = [
                light.position[0],
                light.position[1],
                light.position[2],
                light.radius,
            ];
            out.point_color[i] = [
                light.color[0],
                light.color[1],
                light.color[2],
                light.intensity,
            ];
        }
        for (i, light) in spots.iter().copied().enumerate() {
            light.validate()?;
            let p = light.point;
            out.spot_position[i] = [p.position[0], p.position[1], p.position[2], p.radius];
            out.spot_color[i] = [p.color[0], p.color[1], p.color[2], p.intensity];
            out.spot_direction[i] = [
                light.direction[0],
                light.direction[1],
                light.direction[2],
                0.,
            ];
            out.spot_cone[i] = [
                light.inner_angle.to_radians().cos(),
                light.outer_angle.to_radians().cos(),
                0.,
                0.,
            ];
        }
        out.points = points.len();
        out.spots = spots.len();
        Ok(out)
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.points, self.spots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_and_packs_local_lights() {
        let point = PointLight {
            position: [1., 2., 3.],
            radius: 5.,
            intensity: 7.,
            ..Default::default()
        };
        let spot = SpotLight {
            point,
            ..Default::default()
        };
        let lights = MaterialLocalLights::new(&[point], &[spot]).unwrap();
        assert_eq!(lights.counts(), (1, 1));
        assert_eq!(lights.point_position[0], [1., 2., 3., 5.]);
        assert_eq!(lights.spot_color[0][3], 7.);
        assert!(lights.spot_cone[0][0] > lights.spot_cone[0][1]);
        assert!(MaterialLocalLights::new(&[point; MAX_SELECTED_LIGHTS + 1], &[]).is_err());
        assert!(MaterialLocalLights::new(
            &[PointLight {
                radius: 0.,
                ..point
            }],
            &[]
        )
        .is_err());
    }
}
