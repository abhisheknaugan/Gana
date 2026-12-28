//! Explicitly refreshed, box-projected HDR scene reflection capture.
use crate::{
    GlHdrTarget, GlHdrTargetApi, GlMaterialApi, GlMaterialProgram, GlSceneRenderer, GlSceneView,
    GlTextureDevice, GlToneMapApi, MaterialLightSelector, RenderCamera,
};
use std::{cell::Cell, marker::PhantomData, rc::Rc};

/// Fullscreen draw and state entry points for reflection convolution.
#[derive(Clone, Copy)]
pub struct GlProbeFilterApi {
    pub program: GlMaterialApi,
    pub gen_vertex_arrays: unsafe extern "system" fn(i32, *mut u32),
    pub delete_vertex_arrays: unsafe extern "system" fn(i32, *const u32),
    pub bind_vertex_array: unsafe extern "system" fn(u32),
    pub active_texture: unsafe extern "system" fn(u32),
    pub bind_texture: unsafe extern "system" fn(u32, u32),
    pub draw_arrays: unsafe extern "system" fn(u32, i32, i32),
    pub is_enabled: unsafe extern "system" fn(u32) -> u8,
    pub enable: unsafe extern "system" fn(u32),
    pub disable: unsafe extern "system" fn(u32),
    pub get_integer_v: unsafe extern "system" fn(u32, *mut i32),
    pub get_boolean_v: unsafe extern "system" fn(u32, *mut u8),
    pub color_mask: unsafe extern "system" fn(u8, u8, u8, u8),
}

impl From<GlToneMapApi> for GlProbeFilterApi {
    fn from(api: GlToneMapApi) -> Self {
        Self {
            program: api.program,
            gen_vertex_arrays: api.gen_vertex_arrays,
            delete_vertex_arrays: api.delete_vertex_arrays,
            bind_vertex_array: api.bind_vertex_array,
            active_texture: api.active_texture,
            bind_texture: api.bind_texture,
            draw_arrays: api.draw_arrays,
            is_enabled: api.is_enabled,
            enable: api.enable,
            disable: api.disable,
            get_integer_v: api.get_integer_v,
            get_boolean_v: api.get_boolean_v,
            color_mask: api.color_mask,
        }
    }
}

struct ProbePrefilter {
    target: GlHdrTarget,
    api: GlProbeFilterApi,
    program: u32,
    vao: u32,
    uniforms: [i32; 4],
    _thread: PhantomData<Rc<()>>,
}

impl ProbePrefilter {
    unsafe fn new(
        target_api: GlHdrTargetApi,
        api: GlProbeFilterApi,
        size: u32,
        budget: usize,
    ) -> Result<Self, String> {
        let mut target = unsafe { GlHdrTarget::color_only(target_api, budget) };
        target.resize(size * 3, size * 2)?;
        target.allocate_color_mips(size.ilog2())?;
        let program = crate::gl_material_program::compile_gl_program(
            api.program,
            include_str!("../shaders/tone_map.vert"),
            include_str!("../shaders/reflection_prefilter.frag"),
        )?;
        let mut vao = 0;
        let uniforms = [
            c"source_atlas",
            c"source_size",
            c"output_size",
            c"roughness",
        ]
        .map(|name| unsafe { (api.program.uniform_location)(program, name.as_ptr().cast()) });
        unsafe {
            (api.gen_vertex_arrays)(1, &mut vao);
        }
        let error = unsafe { (api.program.get_error)() };
        if vao == 0 || uniforms.iter().any(|&u| u < 0) || error != 0 {
            unsafe {
                if vao != 0 {
                    (api.delete_vertex_arrays)(1, &vao);
                }
                (api.program.delete_program)(program);
            }
            return Err(format!(
                "Reflection filter initialization failed, OpenGL error 0x{error:04x}"
            ));
        }
        Ok(Self {
            target,
            api,
            program,
            vao,
            uniforms,
            _thread: PhantomData,
        })
    }

    fn bytes(&self, size: u32) -> usize {
        self.target.bytes()
            + (1..=size.ilog2())
                .map(|level| {
                    let side = (size >> level) as usize;
                    side * side * 6 * 8
                })
                .sum::<usize>()
    }

    fn render(
        &self,
        source: u32,
        source_size: u32,
        size: u32,
        levels: std::ops::Range<u32>,
        output: [u32; 2],
    ) -> Result<(), String> {
        let api = self.api;
        let error = unsafe { (api.program.get_error)() };
        if error != 0 {
            return Err(format!("Pending OpenGL error 0x{error:04x}"));
        }
        let states = [0x0b71, 0x0be2, 0x0c11, 0x0b90, 0x0b44, 0x8c89];
        let mut enabled = [0; 6];
        let mut mask = [0; 4];
        let (mut active, mut texture, mut program, mut vao) = (0, 0, 0, 0);
        unsafe {
            (api.get_integer_v)(0x84e0, &mut active);
            (api.get_integer_v)(0x8b8d, &mut program);
            (api.get_integer_v)(0x85b5, &mut vao);
            (api.active_texture)(0x84c0);
            (api.get_integer_v)(0x8069, &mut texture);
            (api.get_boolean_v)(0x0c23, mask.as_mut_ptr());
            (api.color_mask)(1, 1, 1, 1);
            for (i, state) in states.into_iter().enumerate() {
                enabled[i] = (api.is_enabled)(state);
                (api.disable)(state);
            }
            (api.program.use_program)(self.program);
            (api.program.uniform_1i)(self.uniforms[0], 0);
            (api.program.uniform_1f)(self.uniforms[1], source_size as f32);
            (api.bind_texture)(0x0de1, source);
            (api.bind_vertex_array)(self.vao);
        }
        let result = (|| {
            for level in levels {
                self.target.begin_color_level(level)?;
                unsafe {
                    (api.program.uniform_1f)(self.uniforms[2], (size >> level) as f32);
                    (api.program.uniform_1f)(self.uniforms[3], level as f32 / size.ilog2() as f32);
                    (api.draw_arrays)(0x0004, 0, 3);
                }
            }
            let error = unsafe { (api.program.get_error)() };
            if error != 0 {
                return Err(format!("Reflection filter draw error 0x{error:04x}"));
            }
            Ok(())
        })();
        let restore = self.target.end(output);
        unsafe {
            (api.bind_vertex_array)(vao as u32);
            (api.bind_texture)(0x0de1, texture as u32);
            (api.program.use_program)(program as u32);
            (api.active_texture)(active as u32);
            (api.color_mask)(mask[0], mask[1], mask[2], mask[3]);
            for (i, state) in states.into_iter().enumerate() {
                if enabled[i] != 0 {
                    (api.enable)(state);
                }
            }
        }
        result.and(restore)
    }
}

impl Drop for ProbePrefilter {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_vertex_arrays)(1, &self.vao);
            (self.api.program.delete_program)(self.program);
        }
    }
}

/// The box controls the influence region and parallax correction in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// The atlas mip chain uses power-of-two faces. Round down to keep
    /// filtering within the authored capture resolution and memory budget.
    pub fn filter_size(self) -> u32 {
        1 << self.face_size.max(1).ilog2()
    }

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
    filter: Option<ProbePrefilter>,
    settings: ReflectionProbeSettings,
    ready: Cell<bool>,
    next_face: Cell<usize>,
    next_filter_level: Cell<u32>,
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
        filter_api: GlProbeFilterApi,
    ) -> Result<Self, String> {
        settings.validate()?;
        let size = settings.filter_size();
        let filter_bytes: usize = (0..=size.ilog2())
            .map(|level| {
                let side = (size >> level) as usize;
                side * side * 6 * 8
            })
            .sum();
        let target_budget = byte_budget
            .checked_sub(filter_bytes)
            .ok_or("Reflection mip budget exceeded")?;
        let mut target = unsafe { GlHdrTarget::new(api, target_budget) };
        target.resize(settings.face_size * 3, settings.face_size * 2)?;
        let filter = Some(unsafe { ProbePrefilter::new(api, filter_api, size, filter_bytes)? });
        Ok(Self {
            target,
            filter,
            settings,
            ready: Cell::new(false),
            next_face: Cell::new(0),
            next_filter_level: Cell::new(0),
        })
    }

    pub fn settings(&self) -> ReflectionProbeSettings {
        self.settings
    }
    pub fn bytes(&self) -> usize {
        self.target.bytes()
            + self
                .filter
                .as_ref()
                .map_or(0, |f| f.bytes(self.settings.filter_size()))
    }
    pub fn texture(&self) -> Option<u32> {
        self.ready
            .get()
            .then(|| {
                self.filter
                    .as_ref()
                    .map_or_else(|| self.target.color_texture(), |f| f.target.color_texture())
            })
            .flatten()
    }

    /// Capture each face into its viewport. Clear the entire atlas in `clear`.
    /// The callback should render the scene and sky using the supplied camera.
    /// Call at a frame boundary with the default framebuffer as the output.
    pub fn capture(
        &self,
        output: [u32; 2],
        clear: impl FnOnce() -> Result<(), String>,
        render_face: impl FnMut(usize, RenderCamera) -> Result<(), String>,
    ) -> Result<(), String> {
        self.reset_capture();
        self.capture_step_with_budget(output, 6, 32, clear, render_face)
            .map(|_| ())
    }

    /// Discard an incomplete capture. The previously published atlas must be
    /// owned by a separate probe while a replacement is being built.
    pub fn reset_capture(&self) {
        self.ready.set(false);
        self.next_face.set(0);
        self.next_filter_level.set(0);
    }

    /// Render up to `face_budget` faces at a frame boundary. The caller must
    /// keep scene inputs stable across steps or reset the capture. Returns
    /// true only after all faces and the filtered atlas have been written.
    pub fn capture_step(
        &self,
        output: [u32; 2],
        face_budget: usize,
        clear: impl FnOnce() -> Result<(), String>,
        render_face: impl FnMut(usize, RenderCamera) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.capture_step_with_budget(output, face_budget, 1, clear, render_face)
    }

    /// Advance capture and filtering with independent per-call work budgets.
    pub fn capture_step_with_budget(
        &self,
        output: [u32; 2],
        face_budget: usize,
        mip_budget: u32,
        clear: impl FnOnce() -> Result<(), String>,
        mut render_face: impl FnMut(usize, RenderCamera) -> Result<(), String>,
    ) -> Result<bool, String> {
        if output.contains(&0)
            || output.iter().any(|v| *v > i32::MAX as u32)
            || face_budget == 0
            || mip_budget == 0
        {
            return Err("Invalid reflection probe output viewport".into());
        }
        if self.ready.get() {
            return Ok(true);
        }
        self.ready.set(false);
        let start = self.next_face.get();
        let end = (start + face_budget.min(6)).min(6);
        let capture = (|| {
            self.target.begin()?;
            if start == 0 {
                clear()?;
            }
            let size = self.settings.face_size;
            for face in start..end {
                self.target.begin_region(
                    [(face as u32 % 3) * size, (face as u32 / 3) * size],
                    [size; 2],
                )?;
                render_face(face, self.settings.camera(face)?)?;
            }
            Ok(())
        })();
        let restore = self.target.end(output);
        if let Err(error) = capture.and(restore) {
            self.reset_capture();
            return Err(error);
        }
        self.next_face.set(end);
        if end < 6 {
            return Ok(false);
        }
        if let Some(filter) = &self.filter {
            let size = self.settings.filter_size();
            let first = self.next_filter_level.get();
            let last = first.saturating_add(mip_budget).min(size.ilog2() + 1);
            if let Err(error) = filter.render(
                self.target
                    .color_texture()
                    .ok_or("Missing reflection source")?,
                self.settings.face_size,
                size,
                first..last,
                output,
            ) {
                self.reset_capture();
                return Err(error);
            }
            self.next_filter_level.set(last);
            if last <= size.ilog2() {
                return Ok(false);
            }
        }
        self.ready.set(true);
        Ok(true)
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
