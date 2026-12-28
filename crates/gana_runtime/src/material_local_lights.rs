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

/// Visible light counts for one type in the uniform fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightSelectionStats {
    pub total: usize,
    pub eligible: usize,
    pub selected: usize,
}

impl LightSelectionStats {
    pub fn omitted(self) -> usize {
        self.eligible.saturating_sub(self.selected)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialLightDiagnostics {
    pub points: LightSelectionStats,
    pub spots: LightSelectionStats,
}

/// Retains selection history to reduce light switching as the camera moves.
#[derive(Default)]
pub struct MaterialLightSelector {
    points: crate::LocalLightSelection,
    spots: crate::LocalLightSelection,
    diagnostics: MaterialLightDiagnostics,
}

impl MaterialLightSelector {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Statistics from the last successful selection for the uniform path.
    pub fn diagnostics(&self) -> MaterialLightDiagnostics {
        self.diagnostics
    }

    /// The visibility callback should conservatively intersect each light's
    /// sphere with the view. Selection is independent for points and spots.
    pub fn select(
        &mut self,
        scene: &gana_core::Scene,
        camera: [f32; 3],
        intersects: impl FnMut([f32; 3], f32) -> bool,
    ) -> Result<MaterialLocalLights, String> {
        self.select_lights(&scene.point_lights, &scene.spot_lights, camera, intersects)
    }

    /// Select from an explicit snapshot, allowing multi-frame captures to
    /// retain the same light inputs while the live scene changes.
    pub fn select_lights(
        &mut self,
        point_lights: &[PointLight],
        spot_lights: &[SpotLight],
        camera: [f32; 3],
        mut intersects: impl FnMut([f32; 3], f32) -> bool,
    ) -> Result<MaterialLocalLights, String> {
        if !camera.iter().all(|v| v.is_finite())
            || point_lights.len() > gana_core::MAX_POINT_LIGHTS
            || spot_lights.len() > gana_core::MAX_SPOT_LIGHTS
        {
            return Err("Invalid local light selection input".into());
        }
        let points = crate::select_local_lights(
            point_lights.iter().copied(),
            camera,
            &mut intersects,
            self.points,
            None,
        );
        let spots = crate::select_local_lights(
            spot_lights.iter().map(|s| s.point),
            camera,
            &mut intersects,
            self.spots,
            None,
        );
        let selected_points: Vec<_> = points.indices().iter().map(|&i| point_lights[i]).collect();
        let selected_spots: Vec<_> = spots.indices().iter().map(|&i| spot_lights[i]).collect();
        let packed = MaterialLocalLights::new(&selected_points, &selected_spots)?;
        self.diagnostics = MaterialLightDiagnostics {
            points: LightSelectionStats {
                total: point_lights.len(),
                eligible: points.eligible(),
                selected: selected_points.len(),
            },
            spots: LightSelectionStats {
                total: spot_lights.len(),
                eligible: spots.eligible(),
                selected: selected_spots.len(),
            },
        };
        self.points = points;
        self.spots = spots;
        Ok(packed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_visible_scene_lights_and_resets_history() {
        let mut scene = gana_core::Scene {
            point_lights: vec![PointLight::default(); 6],
            spot_lights: vec![SpotLight::default()],
            ..Default::default()
        };
        scene.point_lights[5].intensity = 100.;
        let mut selector = MaterialLightSelector::default();
        let lights = selector.select(&scene, [0.; 3], |_, _| true).unwrap();
        assert_eq!(lights.counts(), (4, 1));
        assert_eq!(
            selector.diagnostics().points,
            LightSelectionStats {
                total: 6,
                eligible: 6,
                selected: 4,
            }
        );
        assert_eq!(selector.diagnostics().points.omitted(), 2);
        assert_eq!(lights.point_color[0][3], 100.);
        let hidden = selector.select(&scene, [0.; 3], |_, _| false).unwrap();
        assert_eq!(hidden.counts(), (0, 0));
        assert_eq!(selector.diagnostics().points.eligible, 0);
        assert!(selector.select(&scene, [f32::NAN; 3], |_, _| true).is_err());
        selector.reset();
    }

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
