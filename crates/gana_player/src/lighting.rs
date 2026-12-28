//! Player lighting policy and diagnostics.
use crate::gl;
use gana_core::Scene;
use gana_runtime::{
    GlCameraClusterConfig, GlCameraClusterStats, GlMaterialProgram, MaterialFrame,
    MaterialLightSelector, RenderCamera,
};

pub(crate) struct PlayerLighting {
    selector: MaterialLightSelector,
    clustered: bool,
    cluster_stats: Option<GlCameraClusterStats>,
}

impl PlayerLighting {
    /// The caller keeps the player's GL context current through program destruction.
    pub(crate) unsafe fn new(program: &mut GlMaterialProgram, clustered: bool) -> Self {
        let mut enabled = false;
        if clustered {
            let result = unsafe { gl::cluster_api() }.and_then(|api| unsafe {
                program.enable_camera_clusters(
                    api,
                    GlCameraClusterConfig {
                        cell_size: 8.,
                        dimensions: [16, 8, 16],
                        byte_budget: 32 * 1024 * 1024,
                    },
                )
            });
            match result {
                Ok(()) => enabled = true,
                Err(error) => {
                    eprintln!("Clustered lighting unavailable, using uniform lights: {error}")
                }
            }
        }
        Self {
            selector: MaterialLightSelector::default(),
            clustered: enabled,
            cluster_stats: None,
        }
    }

    pub(crate) fn frame(
        &mut self,
        camera: RenderCamera,
        scene: &Scene,
        program: &mut GlMaterialProgram,
        hour: f64,
    ) -> Result<MaterialFrame, String> {
        let mut frame = camera.scene_material_frame(scene, &mut self.selector)?;
        frame.fog = scene.lighting_at_hour(hour)?.fog;
        frame.surface_wetness = scene
            .weather_at_hour(hour)?
            .map_or(0., |weather| weather.wetness);
        if self.clustered {
            match program.prepare_camera_clusters(
                frame.eye,
                &scene.point_lights,
                &scene.spot_lights,
            ) {
                Ok(stats) => self.cluster_stats = Some(stats),
                Err(error) => {
                    eprintln!(
                        "Clustered lighting failed, using uniform lights for this session: {error}"
                    );
                    program.set_clustered_lights(None);
                    self.clustered = false;
                    self.cluster_stats = None;
                }
            }
        }
        Ok(frame)
    }

    pub(crate) fn description(&self) -> String {
        let stats = self.selector.diagnostics();
        if let Some(cluster) = self.cluster_stats {
            format!(
                "clustered, {} max lights/cell, {} KiB",
                cluster.grid.max_lights_per_cell,
                cluster.payload_bytes / 1024
            )
        } else {
            format!(
                "uniform, {} point and {} spot lights omitted",
                stats.points.omitted(),
                stats.spots.omitted()
            )
        }
    }

    pub(crate) fn payload_bytes(&self) -> usize {
        self.cluster_stats.map_or(0, |stats| stats.payload_bytes)
    }
}
