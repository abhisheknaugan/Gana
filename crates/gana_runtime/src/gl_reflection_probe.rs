//! Explicitly refreshed, box-projected HDR scene reflection capture.
use crate::{
    GlHdrTarget, GlHdrTargetApi, GlMaterialProgram, GlSceneRenderer, GlSceneView, GlTextureDevice,
    MaterialLightSelector, RenderCamera,
};
use std::cell::Cell;

/// The box controls the influence region and parallax correction in world space.
#[derive(Clone, Copy, Debug)]
pub struct ReflectionProbeSettings {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub face_size: u32,
    pub clip: [f32; 2],
}

impl From<gana_core::SceneReflectionProbe> for ReflectionProbeSettings {
    fn from(probe: gana_core::SceneReflectionProbe) -> Self {
        Self {
            center: probe.center,
            half_extents: probe.half_extents,
            face_size: probe.face_size,
            clip: probe.clip,
        }
    }
}

impl ReflectionProbeSettings {
    pub fn validate(self) -> Result<(), String> {
        if !self.center.iter().all(|v| v.is_finite())
            || !self.half_extents.iter().all(|v| v.is_finite() && *v > 0.)
            || !(16..=2048).contains(&self.face_size)
            || !self.clip.iter().all(|v| v.is_finite())
            || self.clip[0] <= 0.
            || self.clip[1] <= self.clip[0]
        {
            return Err("Invalid reflection probe settings".into());
        }
        Ok(())
    }

    /// Face order is +X, -X, +Y, -Y, +Z, -Z. Atlas rows start at the GL bottom.
    pub fn camera(self, face: usize) -> Result<RenderCamera, String> {
        self.validate()?;
        let basis = match face {
            0 => [[0., 0., 1.], [0., 1., 0.], [1., 0., 0.]],
            1 => [[0., 0., -1.], [0., 1., 0.], [-1., 0., 0.]],
            2 => [[1., 0., 0.], [0., 0., 1.], [0., 1., 0.]],
            3 => [[1., 0., 0.], [0., 0., -1.], [0., -1., 0.]],
            4 => [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            5 => [[1., 0., 0.], [0., 1., 0.], [0., 0., -1.]],
            _ => return Err("Invalid reflection probe face".into()),
        };
        RenderCamera::perspective(
            self.center,
            basis,
            std::f32::consts::FRAC_PI_2,
            [self.face_size; 2],
            self.clip,
        )
    }
}

/// A context-owned HDR atlas. Capture is explicit so static probes do not
/// impose six extra scene renders on every frame.
pub struct GlReflectionProbe {
    target: GlHdrTarget,
    settings: ReflectionProbeSettings,
    ready: Cell<bool>,
    generate_mipmap: unsafe extern "system" fn(u32),
}

/// Resources for capturing the static mesh portion of a scene.
pub struct GlReflectionScene<'a> {
    pub scene: &'a gana_core::Scene,
    pub renderer: &'a mut GlSceneRenderer,
    pub textures: &'a mut GlTextureDevice,
    pub program: &'a GlMaterialProgram,
    pub max_instances: usize,
}

impl GlReflectionProbe {
    /// # Safety
    /// The supplied GL context must remain current through use and destruction.
    pub unsafe fn new(
        api: GlHdrTargetApi,
        settings: ReflectionProbeSettings,
        byte_budget: usize,
        generate_mipmap: unsafe extern "system" fn(u32),
    ) -> Result<Self, String> {
        settings.validate()?;
        let levels = if settings.face_size.is_power_of_two() {
            settings.face_size.ilog2()
        } else {
            0
        };
        let mip_bytes: usize = (1..=levels)
            .map(|level| {
                let side = (settings.face_size >> level) as usize;
                side * side * 6 * 8
            })
            .sum();
        let target_budget = byte_budget
            .checked_sub(mip_bytes)
            .ok_or("Reflection mip budget exceeded")?;
        let mut target = unsafe { GlHdrTarget::new(api, target_budget) };
        target.resize(settings.face_size * 3, settings.face_size * 2)?;
        Ok(Self {
            target,
            settings,
            ready: Cell::new(false),
            generate_mipmap,
        })
    }

    pub fn settings(&self) -> ReflectionProbeSettings {
        self.settings
    }
    pub fn bytes(&self) -> usize {
        let levels = if self.settings.face_size.is_power_of_two() {
            self.settings.face_size.ilog2()
        } else {
            0
        };
        self.target.bytes()
            + (1..=levels)
                .map(|level| {
                    let side = (self.settings.face_size >> level) as usize;
                    side * side * 6 * 8
                })
                .sum::<usize>()
    }
    pub fn texture(&self) -> Option<u32> {
        self.ready
            .get()
            .then(|| self.target.color_texture())
            .flatten()
    }

    /// Capture each face into its viewport. Clear the entire atlas in `clear`.
    /// The callback should render the scene and sky using the supplied camera.
    /// Call at a frame boundary with the default framebuffer as the output.
    pub fn capture(
        &self,
        output: [u32; 2],
        clear: impl FnOnce() -> Result<(), String>,
        mut render_face: impl FnMut(usize, RenderCamera) -> Result<(), String>,
    ) -> Result<(), String> {
        if output.contains(&0) || output.iter().any(|v| *v > i32::MAX as u32) {
            return Err("Invalid reflection probe output viewport".into());
        }
        self.ready.set(false);
        let capture = (|| {
            self.target.begin()?;
            clear()?;
            let size = self.settings.face_size;
            for face in 0..6 {
                self.target.begin_region(
                    [(face as u32 % 3) * size, (face as u32 / 3) * size],
                    [size; 2],
                )?;
                render_face(face, self.settings.camera(face)?)?;
            }
            Ok(())
        })();
        let restore = self.target.end(output);
        capture.and(restore)?;
        if self.settings.face_size.is_power_of_two() {
            self.target
                .generate_color_mips(self.settings.face_size.ilog2(), self.generate_mipmap)?;
        }
        self.ready.set(true);
        Ok(())
    }

    /// Capture scene meshes through the production renderer. The optional
    /// background callback can draw the sky before each face's geometry.
    /// Terrain and other specialized draws can use `capture` directly.
    pub fn capture_scene(
        &self,
        output: [u32; 2],
        clear: impl FnOnce() -> Result<(), String>,
        mut background: impl FnMut(RenderCamera) -> Result<(), String>,
        resources: GlReflectionScene<'_>,
    ) -> Result<(), String> {
        // Disable the installed probe during capture to avoid sampling the
        // attachment currently being written. Restore it on either result.
        let previous = resources.program.set_reflection_probe(None)?;
        let mut lights = MaterialLightSelector::default();
        let result = self.capture(output, clear, |_, camera| {
            background(camera)?;
            let frame = camera.scene_material_frame(resources.scene, &mut lights)?;
            resources.renderer.render_culled(
                resources.scene,
                resources.textures,
                resources.program,
                GlSceneView {
                    max_instances: resources.max_instances,
                    material_frame: frame,
                },
            )?;
            Ok(())
        });
        resources.program.set_reflection_probe(previous)?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> ReflectionProbeSettings {
        ReflectionProbeSettings {
            center: [2., 3., 4.],
            half_extents: [10., 5., 10.],
            face_size: 128,
            clip: [0.1, 100.],
        }
    }

    #[test]
    fn faces_cover_the_six_axes_with_consistent_projection() {
        let axes = [
            [1., 0., 0.],
            [-1., 0., 0.],
            [0., 1., 0.],
            [0., -1., 0.],
            [0., 0., 1.],
            [0., 0., -1.],
        ];
        for (face, axis) in axes.into_iter().enumerate() {
            let camera = settings().camera(face).unwrap();
            assert_eq!(camera.forward(), axis);
            assert_eq!(camera.viewport(), [128; 2]);
            let ray = camera.ray_at_ndc([0., 0.]).unwrap();
            for i in 0..3 {
                assert!((ray[i] - axis[i]).abs() < 0.0001);
            }
        }
        assert!(settings().camera(6).is_err());
    }

    #[test]
    fn rejects_invalid_settings() {
        assert!(ReflectionProbeSettings {
            half_extents: [0., 1., 1.],
            ..settings()
        }
        .validate()
        .is_err());
        assert!(ReflectionProbeSettings {
            face_size: 2049,
            ..settings()
        }
        .validate()
        .is_err());
        assert!(ReflectionProbeSettings {
            clip: [1., 0.],
            ..settings()
        }
        .validate()
        .is_err());
    }
}
