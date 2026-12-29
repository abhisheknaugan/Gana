//! Static, scene-authored reflection capture for the Windows player.
use gana_core::{Scene, SceneLighting, SceneReflectionProbe};
use gana_runtime::{
    GlHdrTargetApi, GlMaterialApi, GlMaterialProgram, GlReflectionProbe, GlSceneRenderer,
    GlSkyProgram, GlTextureDevice, GlVegetationRenderer, MaterialLightSelector, SceneTerrain,
    SceneVegetation, SceneVegetationConfig, TerrainCollision, ViewFrustum,
};
use gana_win32 as gl;
use std::{
    ffi::c_void,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

unsafe fn load_entry<T: Copy>(name: &'static [u8]) -> Result<T, String> {
    let pointer = unsafe { gl::wglGetProcAddress(name.as_ptr()) };
    if pointer.is_null()
        || pointer as usize <= 3
        || pointer as usize == usize::MAX
        || std::mem::size_of::<T>() != std::mem::size_of::<*const c_void>()
    {
        return Err("Missing OpenGL framebuffer entry point".into());
    }
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}
macro_rules! entry {
    ($name:literal, $ty:ty) => {
        unsafe { load_entry::<$ty>(concat!($name, "\0").as_bytes())? }
    };
}

unsafe fn target_api() -> Result<GlHdrTargetApi, String> {
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    Ok(GlHdrTargetApi {
        gen_framebuffers: entry!("glGenFramebuffers", Gen),
        delete_framebuffers: entry!("glDeleteFramebuffers", Delete),
        bind_framebuffer: entry!("glBindFramebuffer", Bind),
        framebuffer_texture_2d: entry!(
            "glFramebufferTexture2D",
            unsafe extern "system" fn(u32, u32, u32, u32, i32)
        ),
        check_framebuffer_status: entry!(
            "glCheckFramebufferStatus",
            unsafe extern "system" fn(u32) -> u32
        ),
        gen_renderbuffers: entry!("glGenRenderbuffers", Gen),
        delete_renderbuffers: entry!("glDeleteRenderbuffers", Delete),
        bind_renderbuffer: entry!("glBindRenderbuffer", Bind),
        renderbuffer_storage: entry!(
            "glRenderbufferStorage",
            unsafe extern "system" fn(u32, u32, i32, i32)
        ),
        framebuffer_renderbuffer: entry!(
            "glFramebufferRenderbuffer",
            unsafe extern "system" fn(u32, u32, u32, u32)
        ),
        gen_textures: gl::glGenTextures,
        delete_textures: gl::glDeleteTextures,
        bind_texture: gl::glBindTexture,
        tex_image_2d: gl::glTexImage2D,
        tex_parameter_i: gl::glTexParameteri,
        viewport: gl::glViewport,
        get_error: gl::glGetError,
    })
}

unsafe fn filter_api(api: GlMaterialApi) -> Result<gana_runtime::GlProbeFilterApi, String> {
    Ok(gana_runtime::GlProbeFilterApi {
        program: api,
        gen_vertex_arrays: entry!(
            "glGenVertexArrays",
            unsafe extern "system" fn(i32, *mut u32)
        ),
        delete_vertex_arrays: entry!(
            "glDeleteVertexArrays",
            unsafe extern "system" fn(i32, *const u32)
        ),
        bind_vertex_array: entry!("glBindVertexArray", unsafe extern "system" fn(u32)),
        active_texture: entry!("glActiveTexture", unsafe extern "system" fn(u32)),
        bind_texture: gl::glBindTexture,
        draw_arrays: gl::glDrawArrays,
        is_enabled: gl::glIsEnabled,
        enable: gl::glEnable,
        disable: gl::glDisable,
        get_integer_v: gl::glGetIntegerv,
        get_boolean_v: gl::glGetBooleanv,
        color_mask: gl::glColorMask,
    })
}

#[derive(Default)]
pub struct PlayerReflectionProbe {
    attempted: Option<SceneReflectionProbe>,
    installed: Option<SceneReflectionProbe>,
    stream_schedule: StreamProbeSchedule,
    stream_residency: Option<(SceneReflectionProbe, u64, usize, Vec<gana_core::CellCoord>)>,
    vegetation: Option<ProbeVegetation>,
    motion: MotionProbeSchedule,
    capture_serial: u64,
    pending: Option<PendingProbe>,
    spare: Option<PendingProbe>,
    captured_lighting: Option<(SceneLighting, Instant)>,
    captured_local_lights: Option<LocalLightSnapshot>,
    completed_motion: Option<CaptureSnapshot>,
}

#[derive(Clone)]
struct LocalLightSnapshot {
    points: Arc<[gana_core::PointLight]>,
    spots: Arc<[gana_core::SpotLight]>,
}

impl LocalLightSnapshot {
    fn from_scene(scene: &Scene) -> Self {
        Self {
            points: scene.point_lights.clone().into(),
            spots: scene.spot_lights.clone().into(),
        }
    }

    fn matches(&self, scene: &Scene) -> bool {
        self.points.as_ref() == scene.point_lights.as_slice()
            && self.spots.as_ref() == scene.spot_lights.as_slice()
    }
}

struct PendingProbe {
    settings: SceneReflectionProbe,
    origin: [f64; 3],
    cells: Option<Vec<gana_core::CellCoord>>,
    probe: Rc<GlReflectionProbe>,
    program: GlMaterialProgram,
    sky: Option<GlSkyProgram>,
    terrain: SceneTerrain,
    lights: MaterialLightSelector,
    lighting: SceneLighting,
    local_lights: LocalLightSnapshot,
    scene_snapshot: Option<Scene>,
    motion_snapshot: Option<CaptureSnapshot>,
}

struct ProbeVegetation {
    settings: SceneReflectionProbe,
    origin: [f64; 3],
    cells: Option<Vec<gana_core::CellCoord>>,
    controller: SceneVegetation,
    collision: TerrainCollision,
    observers: [[f64; 2]; 1],
    draw: Option<GlVegetationRenderer>,
}

type MotionSnapshot = Vec<(u64, [f32; 3])>;

#[derive(Default)]
struct CaptureSnapshot {
    positions: MotionSnapshot,
    hidden: Vec<u64>,
}

#[derive(Default)]
struct MotionProbeSchedule {
    baseline: Option<CaptureSnapshot>,
    last_capture: Option<Instant>,
    last_check: Option<Instant>,
    pending: bool,
}

impl MotionProbeSchedule {
    fn observe(&mut self, now: Instant, snapshot: impl FnOnce() -> CaptureSnapshot) -> bool {
        if self.pending
            || self.baseline.is_none()
            || self
                .last_check
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(250))
        {
            return false;
        }
        self.last_check = Some(now);
        let current = snapshot();
        let baseline = self.baseline.as_ref().expect("baseline checked");
        let moved = baseline.hidden != current.hidden
            || baseline.positions.len() != current.positions.len()
            || baseline
                .positions
                .iter()
                .zip(&current.positions)
                .any(|((a, p), (b, q))| {
                    a != b || (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>() >= 0.25
                });
        if moved
            && self
                .last_capture
                .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_secs(1))
        {
            self.pending = true;
            return true;
        }
        false
    }

    fn captured(&mut self, now: Instant, snapshot: CaptureSnapshot) {
        self.baseline = Some(snapshot);
        self.last_capture = Some(now);
        self.last_check = Some(now);
        self.pending = false;
    }
}

fn moving_snapshot(
    session: &gana_runtime::PlaySession,
    probe: SceneReflectionProbe,
) -> MotionSnapshot {
    let scene = session.scene();
    let mut snapshot = Vec::new();
    for object in session.moving_render_objects() {
        // A rotation-independent sphere also covers meshes offset from their origin.
        let bounds = object
            .mesh
            .and_then(|id| scene.asset(id))
            .map(|a| a.mesh.bounds());
        let radius = match bounds {
            Some([lo, hi]) => (0..3)
                .map(|i| (lo[i].abs().max(hi[i].abs()) * object.transform.scale[i].abs()).powi(2))
                .sum::<f32>()
                .sqrt(),
            None if object.mesh.is_none() => object
                .transform
                .scale
                .iter()
                .map(|v| v * v)
                .sum::<f32>()
                .sqrt(),
            None => f32::INFINITY,
        };
        let position = object.transform.position;
        let distance = (0..3)
            .map(|i| (position[i] - probe.center[i]).powi(2))
            .sum::<f32>()
            .sqrt();
        if distance <= probe.clip[1] + radius {
            snapshot.push((object.id, position));
        }
    }
    snapshot.sort_unstable_by_key(|(id, _)| *id);
    snapshot
}

fn capture_snapshot(
    session: &gana_runtime::PlaySession,
    probe: SceneReflectionProbe,
) -> CaptureSnapshot {
    let mut hidden: Vec<u64> = session
        .graph_state()
        .map(|state| {
            state
                .object_visibility()
                .iter()
                .filter_map(|(&id, &visible)| (!visible).then_some(id))
                .collect()
        })
        .unwrap_or_default();
    hidden.sort_unstable();
    CaptureSnapshot {
        positions: moving_snapshot(session, probe),
        hidden,
    }
}

#[derive(Default)]
struct StreamProbeSchedule {
    candidate: Option<(SceneReflectionProbe, Vec<gana_core::CellCoord>, Instant)>,
    completed: Option<(SceneReflectionProbe, Vec<gana_core::CellCoord>)>,
}

impl StreamProbeSchedule {
    fn observe(
        &mut self,
        probe: SceneReflectionProbe,
        cells: &[gana_core::CellCoord],
        now: Instant,
    ) -> bool {
        if self
            .completed
            .as_ref()
            .is_some_and(|(p, c)| *p == probe && c == cells)
        {
            self.candidate = None;
            return false;
        }
        if !self
            .candidate
            .as_ref()
            .is_some_and(|(p, c, _)| *p == probe && c == cells)
        {
            self.candidate = Some((probe, cells.to_vec(), now));
            return false;
        }
        let (_, _, since) = self.candidate.as_ref().expect("candidate checked");
        now.saturating_duration_since(*since) >= Duration::from_millis(250)
    }

    fn complete(&mut self, probe: SceneReflectionProbe, cells: &[gana_core::CellCoord]) {
        self.completed = Some((probe, cells.to_vec()));
        self.candidate = None;
    }

    fn begin_capture(&mut self) {
        // The matching old atlas can remain bound while the replacement prepares.
        self.completed = None;
    }
}

pub struct StreamedProbeView<'a> {
    pub world: &'a gana_player::world::WorldPreview,
    pub output: [u32; 2],
}

pub struct GameProbeView<'a> {
    pub game: &'a gana_player::world::StreamedGame,
    pub scene: &'a Scene,
    pub session: Option<&'a gana_runtime::PlaySession>,
    pub output: [u32; 2],
}

pub struct SessionProbeView<'a> {
    pub session: &'a gana_runtime::PlaySession,
    pub game: Option<&'a gana_player::world::StreamedGame>,
    pub output: [u32; 2],
}

struct ResidentProbeView<'a> {
    world: &'a gana_player::world::WorldPreview,
    scene: &'a Scene,
    session: Option<&'a gana_runtime::PlaySession>,
    generation: u64,
    output: [u32; 2],
    origin: [f64; 3],
}

struct CaptureScene<'a> {
    scene: &'a Scene,
    session: Option<&'a gana_runtime::PlaySession>,
    output: [u32; 2],
    origin: [f64; 3],
    cells: Option<&'a [gana_core::CellCoord]>,
}

impl PlayerReflectionProbe {
    // Dynamic weather and sun motion may change lighting every frame. Limit
    // refreshes and finish the current capture before starting another.
    fn invalidate_lighting(&mut self, scene: &Scene, now: Instant) {
        if self.pending.is_none()
            && self.attempted == scene.reflection_probe
            && self.installed == scene.reflection_probe
            && self.captured_lighting.is_some_and(|(lighting, time)| {
                now.saturating_duration_since(time) >= Duration::from_secs(2)
                    && (lighting != scene.lighting
                        || self
                            .captured_local_lights
                            .as_ref()
                            .is_some_and(|s| !s.matches(scene)))
            })
        {
            self.attempted = None;
            self.stream_schedule = StreamProbeSchedule::default();
        }
    }
    fn prepare_vegetation(
        &mut self,
        scene: &Scene,
        settings: SceneReflectionProbe,
        origin: [f64; 3],
        cells: Option<&[gana_core::CellCoord]>,
    ) -> Result<bool, String> {
        if scene.vegetation_profile.is_none() || scene.terrains.is_empty() {
            self.vegetation = None;
            return Ok(true);
        }
        let matches = self.vegetation.as_ref().is_some_and(|v| {
            v.settings == settings && v.origin == origin && v.cells.as_deref() == cells
        });
        if !matches {
            // Keep capture residency separate from the live session's observer.
            let controller = SceneVegetation::from_scene_in_frame(
                scene,
                SceneVegetationConfig::default(),
                origin,
            )?
            .ok_or("Missing reflection vegetation controller")?;
            self.vegetation = Some(ProbeVegetation {
                settings,
                origin,
                cells: cells.map(<[_]>::to_vec),
                controller,
                collision: TerrainCollision::new(scene)?,
                observers: [[f64::from(settings.center[0]), f64::from(settings.center[2])]],
                draw: None,
            });
        }
        let vegetation = self.vegetation.as_mut().expect("vegetation initialized");
        let update = vegetation.controller.prepare_residency(
            scene,
            &vegetation.collision,
            &vegetation.observers,
            |_, _| 1.,
        )?;
        if update.pending > 0 && update.loaded.is_empty() {
            return Err("Reflection vegetation residency made no progress".into());
        }
        Ok(update.pending == 0)
    }

    /// Refresh after relevant resident cells settle. The capture may contain
    /// a subset of catalog cells when the streaming budget cannot hold all
    /// of them. Unrelated residency changes do not trigger a capture.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    pub unsafe fn update_streamed(
        &mut self,
        view: StreamedProbeView<'_>,
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        unsafe {
            self.update_resident(
                ResidentProbeView {
                    world: view.world,
                    scene: view.world.scene(),
                    session: None,
                    generation: view.world.residency_generation(),
                    output: view.output,
                    origin: [0.; 3],
                },
                api,
                program,
                renderer,
                textures,
            )
        }
    }

    /// Capture the installed gameplay scene in its current local coordinate frame.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    pub unsafe fn update_game_streamed(
        &mut self,
        view: GameProbeView<'_>,
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        unsafe {
            self.update_resident(
                ResidentProbeView {
                    world: view.game.reflection_probe_world(),
                    scene: view.scene,
                    session: view.session,
                    generation: view.game.scene_generation(),
                    output: view.output,
                    origin: view.game.origin().position(),
                },
                api,
                program,
                renderer,
                textures,
            )
        }
    }

    /// Refresh captures for moving session objects at a bounded rate.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    pub unsafe fn update_session(
        &mut self,
        view: SessionProbeView<'_>,
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        let scene = view.session.scene();
        if let Some(probe) = scene.reflection_probe {
            if self.attempted == Some(probe)
                && self
                    .motion
                    .observe(Instant::now(), || capture_snapshot(view.session, probe))
            {
                self.attempted = None;
                self.stream_schedule = StreamProbeSchedule::default();
            }
        } else {
            self.motion = MotionProbeSchedule::default();
        }
        let serial = self.capture_serial;
        if let Some(game) = view.game {
            unsafe {
                self.update_game_streamed(
                    GameProbeView {
                        game,
                        scene,
                        session: Some(view.session),
                        output: view.output,
                    },
                    api,
                    program,
                    renderer,
                    textures,
                )
            }?;
        } else {
            unsafe {
                self.update_in_frame(
                    CaptureScene {
                        scene,
                        session: Some(view.session),
                        output: view.output,
                        origin: [0.; 3],
                        cells: None,
                    },
                    api,
                    program,
                    renderer,
                    textures,
                )
            }?;
        }
        if serial != self.capture_serial && self.installed.is_some() {
            if let Some(probe) = scene.reflection_probe {
                let snapshot = self
                    .completed_motion
                    .take()
                    .unwrap_or_else(|| capture_snapshot(view.session, probe));
                self.motion.captured(Instant::now(), snapshot);
            }
        }
        Ok(())
    }

    unsafe fn update_resident(
        &mut self,
        view: ResidentProbeView<'_>,
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        let (Some(world_probe), Some(probe)) = (
            view.world.scene().reflection_probe,
            view.scene.reflection_probe,
        ) else {
            self.stream_schedule = StreamProbeSchedule::default();
            self.stream_residency = None;
            self.motion = MotionProbeSchedule::default();
            return unsafe {
                self.update_in_frame(
                    CaptureScene {
                        scene: view.scene,
                        session: view.session,
                        output: view.output,
                        origin: view.origin,
                        cells: None,
                    },
                    api,
                    program,
                    renderer,
                    textures,
                )
            };
        };
        let generation = view.generation;
        self.invalidate_lighting(view.scene, Instant::now());
        if self.installed.is_some_and(|installed| installed != probe) {
            program.set_reflection_probe(None)?;
            self.installed = None;
        }
        if !self
            .stream_residency
            .as_ref()
            .is_some_and(|(p, g, _, _)| *p == world_probe && *g == generation)
        {
            let (required, resident) = view.world.reflection_probe_residency(world_probe)?;
            self.stream_residency = Some((world_probe, generation, required, resident));
        }
        let (_, _, required, resident) = self.stream_residency.as_ref().expect("residency checked");
        if *required > 0 && resident.is_empty() {
            self.pending = None;
            self.stream_schedule = StreamProbeSchedule::default();
            self.vegetation = None;
            self.attempted = None;
            program.set_reflection_probe(None)?;
            self.installed = None;
            return Ok(());
        }
        if !self
            .stream_schedule
            .observe(probe, resident, Instant::now())
        {
            return Ok(());
        }
        let resident = resident.clone();
        self.stream_schedule.begin_capture();
        self.attempted = None;
        unsafe {
            self.update_in_frame(
                CaptureScene {
                    scene: view.scene,
                    session: view.session,
                    output: view.output,
                    origin: view.origin,
                    cells: Some(&resident),
                },
                api,
                program,
                renderer,
                textures,
            )
        }?;
        if self.attempted == Some(probe) {
            self.stream_schedule.complete(probe, &resident);
        }
        Ok(())
    }

    /// Capture once when authored settings change. Failure leaves the regular
    /// environment active and is reported once until settings change.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    #[cfg(test)]
    pub unsafe fn update(
        &mut self,
        scene: &Scene,
        output: [u32; 2],
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        for _ in 0..32 {
            unsafe {
                self.update_in_frame(
                    CaptureScene {
                        scene,
                        session: None,
                        output,
                        origin: [0.; 3],
                        cells: None,
                    },
                    api,
                    program,
                    renderer,
                    textures,
                )
            }?;
        }
        Ok(())
    }

    unsafe fn update_in_frame(
        &mut self,
        view: CaptureScene<'_>,
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        let CaptureScene {
            scene,
            session,
            output,
            origin,
            cells,
        } = view;
        let Some(settings) = scene.reflection_probe else {
            self.pending = None;
            self.spare = None;
            self.captured_lighting = None;
            self.captured_local_lights = None;
            if self.attempted.is_none() && self.vegetation.is_none() && self.installed.is_none() {
                return Ok(());
            }
            self.vegetation = None;
            self.attempted = None;
            program.set_reflection_probe(None)?;
            self.installed = None;
            return Ok(());
        };
        self.invalidate_lighting(scene, Instant::now());
        if self.attempted == scene.reflection_probe {
            return Ok(());
        }
        if self
            .installed
            .is_some_and(|installed| installed != settings)
        {
            program.set_reflection_probe(None)?;
            self.installed = None;
        }
        self.attempted = None;
        let use_vegetation = match self.prepare_vegetation(scene, settings, origin, cells) {
            Ok(false) => return Ok(()),
            Ok(true) => self.vegetation.is_some(),
            Err(error) => {
                eprintln!("Reflection vegetation unavailable: {error}");
                self.vegetation = None;
                false
            }
        };
        let result: Result<(), String> = (|| {
            settings.validate()?;
            let mut max_side = 0;
            unsafe { gl::glGetIntegerv(0x0d33, &mut max_side) };
            if max_side <= 0 || settings.face_size * 3 > max_side as u32 {
                return Err("Reflection atlas exceeds the device texture size".into());
            }
            // Keep the published atlas bound until the replacement is complete.
            let matches = self.pending.as_ref().is_some_and(|p| {
                p.settings == settings && p.origin == origin && p.cells.as_deref() == cells
            });
            if !matches {
                self.pending = None;
                let spare = self
                    .spare
                    .take()
                    .filter(|p| Rc::strong_count(&p.probe) == 1 && p.settings == settings);
                self.pending = Some(if let Some(mut spare) = spare {
                    spare.probe.reset_capture();
                    spare.origin = origin;
                    spare.cells = cells.map(<[_]>::to_vec);
                    spare.lighting = scene.lighting;
                    spare.local_lights = LocalLightSnapshot::from_scene(scene);
                    spare
                } else {
                    let probe = Rc::new(unsafe {
                        GlReflectionProbe::new(
                            target_api()?,
                            settings.into(),
                            512 * 1024 * 1024,
                            filter_api(api)?,
                        )?
                    });
                    PendingProbe {
                        settings,
                        origin,
                        cells: cells.map(<[_]>::to_vec),
                        probe,
                        program: unsafe { GlMaterialProgram::new(api)? },
                        sky: None,
                        terrain: SceneTerrain::with_frame_budgets(64, 256, 1024)?,
                        lights: MaterialLightSelector::default(),
                        lighting: scene.lighting,
                        local_lights: LocalLightSnapshot::from_scene(scene),
                        scene_snapshot: None,
                        motion_snapshot: None,
                    }
                });
                let pending = self.pending.as_mut().expect("pending probe");
                pending.scene_snapshot = session.map(|_| scene.clone());
                pending.motion_snapshot = session.map(|s| capture_snapshot(s, settings));
            }
            let pending = self.pending.as_mut().expect("pending probe");
            let capture_scene = pending.scene_snapshot.as_ref().unwrap_or(scene);
            let hidden = pending.motion_snapshot.as_ref().map(|s| &s.hidden);
            let probe = pending.probe.clone();
            let capture_program = &pending.program;
            let sky = &mut pending.sky;
            let terrain = &mut pending.terrain;
            let lights = &mut pending.lights;
            let lighting = pending.lighting;
            let local_lights = pending.local_lights.clone();
            let mut vegetation = self.vegetation.as_mut().filter(|_| use_vegetation);
            if let Some(prepared) = vegetation.as_mut() {
                if prepared.draw.is_none() {
                    let (buffers, draws, _) = unsafe { crate::gl::draw_apis()? };
                    prepared.draw = Some(unsafe {
                        GlVegetationRenderer::new(
                            buffers,
                            draws,
                            64 * 1024 * 1024,
                            64 * 1024 * 1024,
                        )?
                    });
                }
            }
            let complete = probe.capture_step(
                output,
                1,
                || {
                    let color = lighting.environment.ground;
                    unsafe {
                        gl::glClearColor(color[0], color[1], color[2], 1.);
                        gl::glEnable(0x0b71);
                        gl::glClear(0x4100);
                    }
                    Ok(())
                },
                |_, camera| {
                    if lighting.environment.background {
                        if sky.is_none() {
                            *sky = Some(unsafe { GlSkyProgram::new(api)? });
                        }
                        let sky = sky.as_ref().expect("initialized sky");
                        unsafe {
                            gl::glDisable(0x0b71);
                            gl::glDepthMask(0);
                            let mut lighting = lighting;
                            lighting.exposure = 0.;
                            sky.bind(camera, lighting, true);
                            gl::glBegin(7);
                            for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                                gl::glVertex3f(x, y, 0.);
                            }
                            gl::glEnd();
                            sky.unbind();
                            gl::glDepthMask(1);
                            gl::glEnable(0x0b71);
                        }
                    }
                    let mut frame = camera.material_frame(lighting)?;
                    let frustum = ViewFrustum::from_view_projection(frame.view_projection)?;
                    frame.local_lights = lights.select_lights(
                        &local_lights.points,
                        &local_lights.spots,
                        frame.eye,
                        |center, radius| frustum.intersects_sphere(center, radius),
                    )?;
                    let view = camera.terrain_view(settings.clip[1], 2., 256, 65536)?;
                    if session.is_some() {
                        renderer.render_world_filtered(
                            capture_scene,
                            terrain,
                            gana_runtime::GlWorldView {
                                terrain: view,
                                material: &frame,
                            },
                            textures,
                            capture_program,
                            |id| hidden.is_none_or(|ids| ids.binary_search(&id).is_err()),
                        )?;
                    } else {
                        renderer.render_world(
                            capture_scene,
                            terrain,
                            view,
                            textures,
                            capture_program,
                            &frame,
                        )?;
                    }
                    if let Some(prepared) = &mut vegetation {
                        let frustum = ViewFrustum::from_view_projection(frame.view_projection)?;
                        let batches = prepared.controller.update_batches_in_frustum(
                            capture_scene,
                            &prepared.collision,
                            &prepared.observers,
                            |_, _| 1.,
                            &frustum,
                        )?;
                        prepared
                            .draw
                            .as_mut()
                            .expect("vegetation renderer initialized")
                            .render_prepared_lit(
                                capture_scene,
                                batches,
                                textures,
                                capture_program,
                                &frame,
                            )?;
                    }
                    Ok(())
                },
            )?;
            if complete {
                let retired = program.set_reflection_probe(Some(probe))?;
                let mut completed = self.pending.take().expect("completed probe");
                self.completed_motion = completed.motion_snapshot.take();
                completed.scene_snapshot = None;
                self.spare = retired
                    .filter(|p| Rc::strong_count(p) == 1 && p.settings() == settings.into())
                    .map(|p| {
                        completed.probe = p;
                        completed
                    });
                self.installed = Some(settings);
                self.captured_lighting = Some((lighting, Instant::now()));
                self.captured_local_lights = Some(local_lights);
                self.attempted = Some(settings);
                self.capture_serial = self.capture_serial.wrapping_add(1);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.pending = None;
            self.attempted = Some(settings);
            if let Some((_, time)) = &mut self.captured_lighting {
                *time = Instant::now();
            }
            eprintln!("Reflection probe capture unavailable: {error}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lighting_refresh_is_rate_limited_and_does_not_interrupt_capture() {
        let now = Instant::now();
        let settings = SceneReflectionProbe::default();
        let mut scene = Scene {
            reflection_probe: Some(settings),
            ..Default::default()
        };
        let mut player = PlayerReflectionProbe {
            installed: Some(settings),
            attempted: Some(settings),
            captured_lighting: Some((scene.lighting, now)),
            ..Default::default()
        };
        player.invalidate_lighting(&scene, now + Duration::from_secs(3));
        assert_eq!(player.attempted, Some(settings));
        scene.lighting.intensity = 0.25;
        player.invalidate_lighting(&scene, now + Duration::from_secs(1));
        assert_eq!(player.attempted, Some(settings));
        player.invalidate_lighting(&scene, now + Duration::from_secs(2));
        assert_eq!(player.attempted, None);
        assert_eq!(player.installed, Some(settings));
    }

    #[test]
    fn local_light_changes_refresh_after_cooldown_and_preserve_snapshot() {
        let now = Instant::now();
        let settings = SceneReflectionProbe::default();
        let mut scene = Scene {
            reflection_probe: Some(settings),
            point_lights: vec![gana_core::PointLight::default()],
            spot_lights: vec![gana_core::SpotLight::default()],
            ..Default::default()
        };
        let snapshot = LocalLightSnapshot::from_scene(&scene);
        let mut player = PlayerReflectionProbe {
            installed: Some(settings),
            attempted: Some(settings),
            captured_lighting: Some((scene.lighting, now)),
            captured_local_lights: Some(snapshot.clone()),
            ..Default::default()
        };
        scene.point_lights[0].intensity = 2.;
        assert!(!snapshot.matches(&scene));
        assert_ne!(
            snapshot.points[0].intensity,
            scene.point_lights[0].intensity
        );
        player.invalidate_lighting(&scene, now + Duration::from_secs(1));
        assert_eq!(player.attempted, Some(settings));
        player.invalidate_lighting(&scene, now + Duration::from_secs(2));
        assert_eq!(player.attempted, None);
        scene.point_lights[0] = snapshot.points[0];
        scene.spot_lights[0].outer_angle = 45.;
        assert!(!snapshot.matches(&scene));
        assert_ne!(
            snapshot.spots[0].outer_angle,
            scene.spot_lights[0].outer_angle
        );
    }

    #[test]
    #[ignore = "Synthetic synchronized GPU benchmark requiring Windows OpenGL"]
    fn reflection_prefilter_benchmark() {
        #[link(name = "opengl32")]
        extern "system" {
            fn glFinish();
            fn glGetString(name: u32) -> *const u8;
        }
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let renderer = glGetString(0x1f01);
            assert!(!renderer.is_null());
            println!(
                "OpenGL renderer {}",
                std::ffi::CStr::from_ptr(renderer.cast()).to_string_lossy()
            );
            let filter = filter_api(crate::gl::material_api().unwrap()).unwrap();
            for size in [64, 128, 256] {
                let settings = gana_runtime::ReflectionProbeSettings {
                    center: [0.; 3],
                    half_extents: [1.; 3],
                    face_size: size,
                    clip: [0.1, 10.],
                };
                let probe =
                    GlReflectionProbe::new(target_api().unwrap(), settings, 512 << 20, filter)
                        .unwrap();
                let mut times = Vec::new();
                for iteration in 0..6 {
                    glFinish();
                    let start = Instant::now();
                    probe
                        .capture(
                            [128; 2],
                            || {
                                gl::glClearColor(0.2, 0.4, 0.8, 1.);
                                gl::glClear(0x4100);
                                Ok(())
                            },
                            |_, _| Ok(()),
                        )
                        .unwrap();
                    glFinish();
                    if iteration > 0 {
                        times.push(start.elapsed().as_secs_f64() * 1000.);
                    }
                }
                times.sort_by(f64::total_cmp);
                println!("Synthetic reflection capture and GGX filter {size}: median {:.3} ms, max {:.3} ms, {} bytes", times[2], times[4], probe.bytes());
            }
        }
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn reflection_capture_steps_publish_only_complete_atlases() {
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let filter = filter_api(crate::gl::material_api().unwrap()).unwrap();
            let probe = GlReflectionProbe::new(
                target_api().unwrap(),
                gana_runtime::ReflectionProbeSettings {
                    center: [0.; 3],
                    half_extents: [1.; 3],
                    face_size: 16,
                    clip: [0.1, 10.],
                },
                1 << 20,
                filter,
            )
            .unwrap();
            let mut faces = Vec::new();
            let mut clears = 0;
            for step in 0..7 {
                let done = probe
                    .capture_step(
                        [128; 2],
                        2,
                        || {
                            clears += 1;
                            gl::glClear(0x4100);
                            Ok(())
                        },
                        |face, _| {
                            faces.push(face);
                            Ok(())
                        },
                    )
                    .unwrap();
                assert_eq!(done, step == 6);
                assert_eq!(probe.texture().is_some(), done);
            }
            assert_eq!(faces, (0..6).collect::<Vec<_>>());
            assert_eq!(clears, 1);
            probe.reset_capture();
            assert!(probe
                .capture_step([128; 2], 1, || Ok(()), |_, _| Err("interrupted".into()))
                .is_err());
            assert!(probe.texture().is_none());
            assert!(!probe
                .capture_step(
                    [128; 2],
                    1,
                    || Ok(()),
                    |face, _| {
                        assert_eq!(face, 0);
                        Ok(())
                    }
                )
                .unwrap());
        }
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn reflection_prefilter_crosses_faces() {
        #[link(name = "opengl32")]
        extern "system" {
            fn glGetTexImage(target: u32, level: i32, format: u32, ty: u32, data: *mut c_void);
        }
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let filter = filter_api(crate::gl::material_api().unwrap()).unwrap();
            let settings = gana_runtime::ReflectionProbeSettings {
                center: [0.; 3],
                half_extents: [1.; 3],
                face_size: 32,
                clip: [0.1, 10.],
            };
            assert!(GlReflectionProbe::new(
                target_api().unwrap(),
                settings,
                32 * 32 * 6 * 12,
                filter
            )
            .is_err());
            let non_power = GlReflectionProbe::new(
                target_api().unwrap(),
                gana_runtime::ReflectionProbeSettings {
                    face_size: 33,
                    ..settings
                },
                1 << 20,
                filter,
            )
            .unwrap();
            assert_eq!(
                non_power.bytes(),
                33 * 33 * 6 * 12
                    + (0..=5)
                        .map(|l| (32usize >> l).pow(2) * 6 * 8)
                        .sum::<usize>()
            );
            non_power
                .capture(
                    [128; 2],
                    || {
                        gl::glClearColor(0.25, 0.5, 0.75, 1.);
                        gl::glClear(0x4100);
                        Ok(())
                    },
                    |_, _| Ok(()),
                )
                .unwrap();
            gl::glBindTexture(0x0de1, non_power.texture().unwrap());
            let mut resampled = vec![0f32; 96 * 64 * 4];
            glGetTexImage(0x0de1, 0, 0x1908, 0x1406, resampled.as_mut_ptr().cast());
            gl::glBindTexture(0x0de1, 0);
            assert!((resampled[0] - 0.25).abs() < 0.01);
            assert!((resampled[1] - 0.5).abs() < 0.01);
            drop(non_power);
            let probe =
                GlReflectionProbe::new(target_api().unwrap(), settings, 1 << 20, filter).unwrap();
            assert!(probe.bytes() > 32 * 32 * 6 * 12);
            probe
                .capture(
                    [128; 2],
                    || {
                        gl::glDisable(0x0c11);
                        gl::glClear(0x4100);
                        Ok(())
                    },
                    |face, _| {
                        gl::glEnable(0x0c11);
                        for y in 0..2 {
                            for x in 0..2 {
                                gl::glScissor(
                                    (face as i32 % 3) * 32 + x * 16,
                                    (face as i32 / 3) * 32 + y * 16,
                                    16,
                                    16,
                                );
                                gl::glClearColor(face as f32 + 1., x as f32, y as f32, 1.);
                                gl::glClear(0x4000);
                            }
                        }
                        gl::glDisable(0x0c11);
                        if face == 5 {
                            gl::glEnable(0x0c11);
                            gl::glColorMask(0, 1, 0, 1);
                        }
                        Ok(())
                    },
                )
                .unwrap();
            assert_ne!(gl::glIsEnabled(0x0c11), 0);
            let mut mask = [0u8; 4];
            gl::glGetBooleanv(0x0c23, mask.as_mut_ptr());
            assert_eq!(mask, [0, 1, 0, 1]);
            gl::glDisable(0x0c11);
            gl::glColorMask(1, 1, 1, 1);
            gl::glBindTexture(0x0de1, probe.texture().unwrap());
            let mut base = vec![0f32; 32 * 3 * 32 * 2 * 4];
            glGetTexImage(0x0de1, 0, 0x1908, 0x1406, base.as_mut_ptr().cast());
            let mut last = [0f32; 3 * 2 * 4];
            glGetTexImage(0x0de1, 5, 0x1908, 0x1406, last.as_mut_ptr().cast());
            gl::glBindTexture(0x0de1, 0);
            assert_eq!(gl::glGetError(), 0);
            for face in 0..6 {
                for y in 0..2 {
                    for x in 0..2 {
                        let index =
                            (((face / 3 * 32 + y * 16 + 8) * 96) + face % 3 * 32 + x * 16 + 8) * 4;
                        assert!(
                            (base[index] - (face as f32 + 1.)).abs() < 0.01,
                            "face {face}"
                        );
                        assert!((base[index + 1] - x as f32).abs() < 0.01, "face {face} x");
                        assert!((base[index + 2] - y as f32).abs() < 0.01, "face {face} y");
                    }
                }
            }
            assert!(
                last[0] > 1.1 && last[0] < 5.9,
                "cross-face filter: {last:?}"
            );
        }
    }

    #[test]
    fn motion_refresh_uses_capture_baseline_and_bounds_frequency() {
        let now = Instant::now();
        let mut schedule = MotionProbeSchedule::default();
        let positions = |x| CaptureSnapshot {
            positions: vec![(1, [x, 0., 0.])],
            ..Default::default()
        };
        schedule.captured(now, positions(0.));
        assert!(
            !schedule.observe(now + Duration::from_millis(100), || panic!(
                "sampled too early"
            ))
        );
        assert!(!schedule.observe(now + Duration::from_millis(250), || positions(0.3)));
        assert!(!schedule.observe(now + Duration::from_millis(500), || positions(0.6)));
        assert!(schedule.observe(now + Duration::from_secs(1), || positions(0.6)));
        assert!(!schedule.observe(now + Duration::from_secs(2), || panic!("capture pending")));
        schedule.captured(now + Duration::from_secs(2), positions(0.6));
        assert!(!schedule.observe(now + Duration::from_secs(3), || positions(0.6)));
        assert!(
            schedule.observe(now + Duration::from_millis(3250), || CaptureSnapshot {
                hidden: vec![1],
                ..positions(0.6)
            })
        );
    }

    #[test]
    fn moving_snapshot_tracks_only_objects_in_capture_range() {
        let mut scene = Scene::default();
        for (id, x) in [(1, 2.), (2, 1000.)] {
            scene.objects.push(gana_core::SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: gana_core::Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        let mut session = gana_runtime::PlaySession::new(&scene, [0., 10., 0.]).unwrap();
        session
            .set_kinematic_positions(&[(1, [2., 0., 0.]), (2, [1000., 0., 0.])])
            .unwrap();
        let probe = SceneReflectionProbe {
            center: [0.; 3],
            clip: [0.1, 10.],
            ..Default::default()
        };
        assert_eq!(moving_snapshot(&session, probe), vec![(1, [2., 0., 0.])]);
        session
            .set_kinematic_positions(&[(1, [30., 0., 0.]), (2, [3., 0., 0.])])
            .unwrap();
        assert_eq!(moving_snapshot(&session, probe), vec![(2, [3., 0., 0.])]);
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn moving_object_refreshes_reflection_atlas() {
        #[link(name = "opengl32")]
        extern "system" {
            fn glGetTexImage(target: u32, level: i32, format: u32, ty: u32, data: *mut c_void);
        }
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let (buffers, draws, texture_api) = crate::gl::draw_apis().unwrap();
            let program = GlMaterialProgram::new(api).unwrap();
            let mut renderer = GlSceneRenderer::new(buffers, draws, 8_000_000, 8_000_000).unwrap();
            let mut textures = GlTextureDevice::new(texture_api, 8_000_000);
            let mut scene = Scene {
                reflection_probe: Some(SceneReflectionProbe {
                    center: [0., 1., 0.],
                    face_size: 32,
                    clip: [0.1, 20.],
                    ..Default::default()
                }),
                ..Default::default()
            };
            scene.objects.push(gana_core::SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Moving cube".into(),
                transform: Default::default(),
            });
            let mut session = gana_runtime::PlaySession::new(&scene, [0., 10., 0.]).unwrap();
            session
                .set_kinematic_positions(&[(1, [0., 1., 4.])])
                .unwrap();
            let mut player = PlayerReflectionProbe::default();
            let read = |player: &mut PlayerReflectionProbe,
                        session: &gana_runtime::PlaySession,
                        renderer: &mut GlSceneRenderer,
                        textures: &mut GlTextureDevice| {
                for _ in 0..32 {
                    player
                        .update_session(
                            SessionProbeView {
                                session,
                                game: None,
                                output: [128; 2],
                            },
                            api,
                            &program,
                            renderer,
                            textures,
                        )
                        .unwrap();
                }
                let probe = program
                    .set_reflection_probe(None)
                    .unwrap()
                    .expect("captured probe");
                let mut pixels = vec![0f32; 32 * 3 * 32 * 2 * 4];
                gl::glBindTexture(0x0de1, probe.texture().unwrap());
                glGetTexImage(0x0de1, 0, 0x1908, 0x1406, pixels.as_mut_ptr().cast());
                gl::glBindTexture(0x0de1, 0);
                program.set_reflection_probe(Some(probe)).unwrap();
                pixels
            };
            let before = read(&mut player, &session, &mut renderer, &mut textures);
            assert_eq!(player.capture_serial, 1);
            let original = program.set_reflection_probe(None).unwrap().unwrap();
            let original_texture = original.texture().unwrap();
            program.set_reflection_probe(Some(original)).unwrap();
            session
                .set_kinematic_positions(&[(1, [4., 1., 0.])])
                .unwrap();
            let past = Instant::now() - Duration::from_secs(2);
            player.motion.last_capture = Some(past);
            player.motion.last_check = Some(past);
            let after = read(&mut player, &session, &mut renderer, &mut textures);
            assert_eq!(player.capture_serial, 2);
            let refreshed = program.set_reflection_probe(None).unwrap().unwrap();
            assert_ne!(original_texture, refreshed.texture().unwrap());
            program.set_reflection_probe(Some(refreshed)).unwrap();
            assert!(before.iter().zip(after).any(|(a, b)| (a - b).abs() > 0.01));
            session
                .set_kinematic_positions(&[(1, [-4., 1., 0.])])
                .unwrap();
            player.motion.last_capture = Some(past);
            player.motion.last_check = Some(past);
            read(&mut player, &session, &mut renderer, &mut textures);
            let recycled = program.set_reflection_probe(None).unwrap().unwrap();
            assert_eq!(original_texture, recycled.texture().unwrap());
            assert_eq!(player.capture_serial, 3);
            program.set_reflection_probe(Some(recycled)).unwrap();
        }
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn vegetation_changes_reflection_atlas() {
        use gana_core::{
            HeightField, Mesh, MeshAsset, SceneObject, TerrainAsset, VegetationLod,
            VegetationMeshBinding, VegetationProfile, VegetationSettings, VegetationSpecies,
        };
        #[link(name = "opengl32")]
        extern "system" {
            fn glGetTexImage(target: u32, level: i32, format: u32, ty: u32, data: *mut c_void);
        }
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let (buffers, draws, texture_api) = crate::gl::draw_apis().unwrap();
            let program = GlMaterialProgram::new(api).unwrap();
            let mut renderer = GlSceneRenderer::new(buffers, draws, 8_000_000, 8_000_000).unwrap();
            let mut textures = GlTextureDevice::new(texture_api, 8_000_000);
            let mut scene = Scene {
                reflection_probe: Some(SceneReflectionProbe {
                    center: [12., 2., 12.],
                    face_size: 32,
                    clip: [0.1, 20.],
                    ..Default::default()
                }),
                ..Default::default()
            };
            let field = HeightField::flat(33, 33, 1., 0.).unwrap();
            let ground = scene
                .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
                .unwrap();
            scene.terrains.push(TerrainAsset {
                mesh: ground,
                field,
            });
            scene.objects.push(SceneObject {
                id: 1,
                parent: None,
                mesh: Some(ground),
                material: None,
                name: "Ground".into(),
                transform: Default::default(),
            });
            let plant = Mesh::new(
                vec![[-1., 0., 0.], [1., 0., 0.], [0., 4., 0.]],
                vec![[0, 1, 2], [2, 1, 0]],
            )
            .unwrap();
            let plant = scene
                .add_asset(MeshAsset::new("Plant".into(), plant).unwrap())
                .unwrap();
            scene.vegetation_profile = Some(
                VegetationProfile::new(
                    VegetationSettings {
                        spacing: 2.,
                        density: 1.,
                        max_slope_degrees: 45.,
                        seed: 7,
                    },
                    vec![VegetationSpecies {
                        id: 1,
                        weight: 1.,
                        scale: [1., 1.],
                    }],
                    VegetationLod::new(5., 10., 20., 0.5, 3).unwrap(),
                )
                .unwrap(),
            );
            scene.vegetation_mesh_bindings.push(VegetationMeshBinding {
                species: 1,
                mesh: plant,
            });
            let mut preparation = PlayerReflectionProbe::default();
            let settings = scene.reflection_probe.unwrap();
            let cells = [gana_core::CellCoord { x: 0, z: 0 }];
            assert!(!preparation
                .prepare_vegetation(&scene, settings, [0.; 3], Some(&cells))
                .unwrap());
            let first_count = preparation
                .vegetation
                .as_ref()
                .unwrap()
                .controller
                .stream()
                .metrics()
                .generated_chunks;
            assert!(first_count <= 2);
            while !preparation
                .prepare_vegetation(&scene, settings, [0.; 3], Some(&cells))
                .unwrap()
            {}
            let changed_cells = [cells[0], gana_core::CellCoord { x: 1, z: 0 }];
            assert!(!preparation
                .prepare_vegetation(&scene, settings, [0.; 3], Some(&changed_cells))
                .unwrap());
            let read = |player: &mut PlayerReflectionProbe,
                        scene: &Scene,
                        renderer: &mut GlSceneRenderer,
                        textures: &mut GlTextureDevice| {
                for _ in 0..4096 {
                    player
                        .update(scene, [128; 2], api, &program, renderer, textures)
                        .unwrap();
                    if player.attempted == scene.reflection_probe {
                        break;
                    }
                    assert!(program.set_reflection_probe(None).unwrap().is_none());
                }
                let probe = program
                    .set_reflection_probe(None)
                    .unwrap()
                    .expect("captured probe");
                let mut pixels = vec![0f32; 32 * 3 * 32 * 2 * 4];
                gl::glBindTexture(0x0de1, probe.texture().unwrap());
                glGetTexImage(0x0de1, 0, 0x1908, 0x1406, pixels.as_mut_ptr().cast());
                gl::glBindTexture(0x0de1, 0);
                pixels
            };
            let plants = read(
                &mut PlayerReflectionProbe::default(),
                &scene,
                &mut renderer,
                &mut textures,
            );
            scene.vegetation_profile = None;
            scene.vegetation_mesh_bindings.clear();
            let bare = read(
                &mut PlayerReflectionProbe::default(),
                &scene,
                &mut renderer,
                &mut textures,
            );
            let changed = plants
                .iter()
                .zip(bare)
                .filter(|(a, b)| (**a - *b).abs() > 0.01)
                .count();
            assert!(
                changed > 100,
                "Vegetation did not affect the reflection atlas: {changed}"
            );
        }
    }

    #[test]
    fn streamed_capture_waits_for_stable_relevant_cells() {
        let mut schedule = StreamProbeSchedule::default();
        let probe = SceneReflectionProbe::default();
        let a = [gana_core::CellCoord { x: 0, z: 0 }];
        let b = [a[0], gana_core::CellCoord { x: 1, z: 0 }];
        let now = Instant::now();
        assert!(!schedule.observe(probe, &a, now));
        assert!(!schedule.observe(probe, &b, now + Duration::from_millis(200)));
        assert!(!schedule.observe(probe, &b, now + Duration::from_millis(449)));
        assert!(schedule.observe(probe, &b, now + Duration::from_millis(450)));
        schedule.complete(probe, &b);
        assert!(!schedule.observe(probe, &a, now + Duration::from_millis(500)));
        assert!(!schedule.observe(probe, &b, now + Duration::from_millis(800)));
        assert!(!schedule.observe(probe, &a, now + Duration::from_millis(900)));
        assert!(schedule.observe(probe, &a, now + Duration::from_millis(1150)));
        schedule.begin_capture();
        assert!(!schedule.observe(probe, &b, now + Duration::from_millis(1200)));
        assert!(schedule.observe(probe, &b, now + Duration::from_millis(1450)));
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn streamed_probe_captures_after_cell_load() {
        use gana_core::{Mesh, MeshAsset, SceneObject, Transform};
        use gana_player::world::WorldPreview;
        use gana_runtime::WorldBundle;
        use std::time::{SystemTime, UNIX_EPOCH};

        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let parent = std::env::temp_dir();
                if self.0.parent() == Some(parent.as_path())
                    && self
                        .0
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("gana-probe-test-"))
                {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-probe-test-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let scratch = Scratch(root);
        let bundle = scratch.0.join("world");
        let mut scene = Scene {
            reflection_probe: Some(SceneReflectionProbe::default()),
            ..Default::default()
        };
        let mesh = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let id = scene
            .add_asset(MeshAsset::new("Triangle".into(), mesh).unwrap())
            .unwrap();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Triangle".into(),
            transform: Transform::default(),
        });
        WorldBundle::export_new(&bundle, &scene, 100.).unwrap();
        let mut world = WorldPreview::open(&bundle).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while world
            .reflection_probe_residency(scene.reflection_probe.unwrap())
            .unwrap()
            .1
            .is_empty()
        {
            world.update([0., 0.]).unwrap();
            assert!(Instant::now() < deadline, "probe cell did not load");
            std::thread::sleep(Duration::from_millis(2));
        }
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let (buffers, draws, textures) = crate::gl::draw_apis().unwrap();
            let program = GlMaterialProgram::new(api).unwrap();
            let mut renderer = GlSceneRenderer::new(buffers, draws, 1_000_000, 1_000_000).unwrap();
            let mut textures = GlTextureDevice::new(textures, 1_000_000);
            let mut player = PlayerReflectionProbe::default();
            loop {
                player
                    .update_streamed(
                        StreamedProbeView {
                            world: &world,
                            output: [128; 2],
                        },
                        api,
                        &program,
                        &mut renderer,
                        &mut textures,
                    )
                    .unwrap();
                if player.stream_schedule.completed.is_some() {
                    break;
                }
                assert!(Instant::now() < deadline, "probe capture did not settle");
                std::thread::sleep(Duration::from_millis(5));
            }
            let probe = program
                .set_reflection_probe(None)
                .unwrap()
                .expect("captured streamed probe");
            assert!(probe.texture().is_some());
            program.set_reflection_probe(Some(probe.clone())).unwrap();
            player
                .update_streamed(
                    StreamedProbeView {
                        world: &world,
                        output: [128; 2],
                    },
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            assert!(Rc::ptr_eq(
                &probe,
                &program.set_reflection_probe(None).unwrap().unwrap()
            ));
            let (game, _, session) = gana_player::world::StreamedGame::start(&bundle).unwrap();
            let mut gameplay_probe = PlayerReflectionProbe::default();
            loop {
                gameplay_probe
                    .update_game_streamed(
                        GameProbeView {
                            game: &game,
                            scene: session.scene(),
                            session: Some(&session),
                            output: [128; 2],
                        },
                        api,
                        &program,
                        &mut renderer,
                        &mut textures,
                    )
                    .unwrap();
                if gameplay_probe.stream_schedule.completed.is_some() {
                    break;
                }
                assert!(Instant::now() < deadline, "gameplay probe did not settle");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(program
                .set_reflection_probe(None)
                .unwrap()
                .unwrap()
                .texture()
                .is_some());
        }
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn authored_probe_is_captured_once_and_removed() {
        let _window = crate::window::Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let (buffers, draws, textures) = crate::gl::draw_apis().unwrap();
            let program = GlMaterialProgram::new(api).unwrap();
            let mut renderer = GlSceneRenderer::new(buffers, draws, 1_000_000, 1_000_000).unwrap();
            let mut textures = GlTextureDevice::new(textures, 1_000_000);
            let mut scene = Scene {
                reflection_probe: Some(SceneReflectionProbe::default()),
                ..Default::default()
            };
            let field = gana_core::HeightField::flat(65, 65, 1., 4.).unwrap();
            let mesh = scene
                .add_asset(
                    gana_core::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap(),
                )
                .unwrap();
            scene.terrains.push(gana_core::TerrainAsset { mesh, field });
            scene.objects.push(gana_core::SceneObject {
                id: 1,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Terrain".into(),
                transform: Default::default(),
            });
            scene.lighting.environment.background = true;
            let mut player = PlayerReflectionProbe::default();
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            let probe = program
                .set_reflection_probe(None)
                .unwrap()
                .expect("captured probe");
            assert!(probe.texture().is_some());
            program.set_reflection_probe(Some(probe.clone())).unwrap();
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            let same = program.set_reflection_probe(None).unwrap().unwrap();
            assert!(Rc::ptr_eq(&probe, &same));
            program.set_reflection_probe(Some(same)).unwrap();
            scene.reflection_probe = None;
            player
                .update(
                    &scene,
                    [128; 2],
                    api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )
                .unwrap();
            assert!(program.set_reflection_probe(None).unwrap().is_none());
        }
    }
}
