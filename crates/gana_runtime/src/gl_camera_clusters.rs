//! Opt-in camera-centered clustered lighting preparation.
use crate::{
    ClusteredLightFrame, GlClusterApi, GlClusteredLights, LightGridLayout, LightGridStats,
};
use gana_core::{PointLight, SpotLight};

#[derive(Clone, Copy, Debug)]
pub struct GlCameraClusterConfig {
    pub cell_size: f32,
    pub dimensions: [usize; 3],
    /// Maximum payload bytes for one GPU snapshot, excluding driver overhead.
    pub byte_budget: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlCameraClusterAction {
    Reused,
    ShadingUpdated,
    Updated,
    Allocated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlCameraClusterStats {
    pub action: GlCameraClusterAction,
    pub payload_bytes: usize,
    pub grid: LightGridStats,
}

struct Inputs {
    layout: LightGridLayout,
    points: Vec<PointLight>,
    spots: Vec<SpotLight>,
    frame: ClusteredLightFrame,
    grid_stats: LightGridStats,
}

fn same_point_geometry(a: PointLight, b: PointLight) -> bool {
    a.position == b.position && a.radius == b.radius && (a.intensity == 0.) == (b.intensity == 0.)
}

fn same_geometry(a: &Inputs, points: &[PointLight], spots: &[SpotLight]) -> bool {
    a.points.len() == points.len()
        && a.spots.len() == spots.len()
        && a.points
            .iter()
            .zip(points)
            .all(|(&x, &y)| same_point_geometry(x, y))
        && a.spots.iter().zip(spots).all(|(x, y)| {
            same_point_geometry(x.point, y.point)
                && x.direction == y.direction
                && x.outer_angle == y.outer_angle
        })
}

pub(crate) struct CameraClusters {
    api: GlClusterApi,
    config: GlCameraClusterConfig,
    last: Option<Inputs>,
}

impl CameraClusters {
    pub(crate) fn new(api: GlClusterApi, config: GlCameraClusterConfig) -> Result<Self, String> {
        LightGridLayout::around([0.; 3], config.cell_size, config.dimensions)?;
        if config.byte_budget == 0 {
            return Err("Camera light grid requires a nonzero GPU budget".into());
        }
        Ok(Self {
            api,
            config,
            last: None,
        })
    }

    pub(crate) fn prepare(
        &mut self,
        gpu: &mut Option<GlClusteredLights>,
        camera: [f32; 3],
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<GlCameraClusterStats, String> {
        let result = self.prepare_inner(gpu, camera, points, spots);
        if result.is_err() {
            // A failed update may have partially changed the GPU buffers.
            *gpu = None;
            self.last = None;
        }
        result
    }

    fn prepare_inner(
        &mut self,
        gpu: &mut Option<GlClusteredLights>,
        camera: [f32; 3],
        points: &[PointLight],
        spots: &[SpotLight],
    ) -> Result<GlCameraClusterStats, String> {
        let layout =
            LightGridLayout::around(camera, self.config.cell_size, self.config.dimensions)?;
        if let (Some(last), Some(existing)) = (&mut self.last, gpu.as_mut()) {
            if last.layout == layout && last.points == points && last.spots == spots {
                return Ok(GlCameraClusterStats {
                    action: GlCameraClusterAction::Reused,
                    payload_bytes: existing.bytes(),
                    grid: last.grid_stats,
                });
            }
            if last.layout == layout && same_geometry(last, points, spots) {
                last.frame.refresh_records(points, spots)?;
                existing.update_shading(&last.frame)?;
                last.points.copy_from_slice(points);
                last.spots.copy_from_slice(spots);
                return Ok(GlCameraClusterStats {
                    action: GlCameraClusterAction::ShadingUpdated,
                    payload_bytes: existing.bytes(),
                    grid: last.grid_stats,
                });
            }
        }
        let frame = ClusteredLightFrame::build_with_budget(
            layout.origin,
            layout.cell_size,
            layout.dimensions,
            points,
            spots,
            self.config.byte_budget,
        )?;
        let grid_stats = frame.stats();
        let action = if let Some(existing) = gpu.as_mut().filter(|g| g.can_update(&frame)) {
            existing.update(&frame)?;
            GlCameraClusterAction::Updated
        } else {
            // The API was validated when camera clustering was enabled.
            let replacement = unsafe {
                GlClusteredLights::with_budget(self.api, &frame, self.config.byte_budget)?
            };
            *gpu = Some(replacement);
            GlCameraClusterAction::Allocated
        };
        self.last = Some(Inputs {
            layout,
            points: points.to_vec(),
            spots: spots.to_vec(),
            frame,
            grid_stats,
        });
        Ok(GlCameraClusterStats {
            action,
            payload_bytes: gpu.as_ref().unwrap().bytes(),
            grid: grid_stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_changes_require_rebuilding_membership() {
        let point = PointLight::default();
        let spot = SpotLight::default();
        let frame = ClusteredLightFrame::build([0.; 3], 1., [1; 3], &[point], &[spot]).unwrap();
        let inputs = Inputs {
            layout: frame.layout(),
            points: vec![point],
            spots: vec![spot],
            grid_stats: frame.stats(),
            frame,
        };
        assert!(same_geometry(
            &inputs,
            &[PointLight {
                intensity: 2.,
                color: [0.5; 3],
                ..point
            }],
            &[SpotLight {
                inner_angle: 10.,
                ..spot
            }]
        ));
        assert!(!same_geometry(
            &inputs,
            &[PointLight {
                intensity: 0.,
                ..point
            }],
            &[spot]
        ));
        assert!(!same_geometry(
            &inputs,
            &[PointLight {
                radius: 2.,
                ..point
            }],
            &[spot]
        ));
        assert!(!same_geometry(
            &inputs,
            &[point],
            &[SpotLight {
                direction: [1., 0., 0.],
                ..spot
            }]
        ));
        assert!(!same_geometry(
            &inputs,
            &[point],
            &[SpotLight {
                outer_angle: 40.,
                ..spot
            }]
        ));
        assert!(!same_geometry(&inputs, &[], &[spot]));
    }
}
