//! Static, scene-authored reflection capture for the Windows player.
use gana_core::{Scene, SceneReflectionProbe};
use gana_runtime::{
    GlHdrTargetApi, GlMaterialApi, GlMaterialProgram, GlReflectionProbe, GlSceneRenderer,
    GlSkyProgram, GlTextureDevice, MaterialLightSelector, SceneTerrain,
};
use gana_win32 as gl;
use std::{
    ffi::c_void,
    rc::Rc,
    time::{Duration, Instant},
};

unsafe fn target_api() -> Result<GlHdrTargetApi, String> {
    unsafe fn load<T: Copy>(name: &'static [u8]) -> Result<T, String> {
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
            unsafe { load::<$ty>(concat!($name, "\0").as_bytes())? }
        };
    }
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

#[derive(Default)]
pub struct PlayerReflectionProbe {
    attempted: Option<SceneReflectionProbe>,
    stream_schedule: StreamProbeSchedule,
    stream_residency: Option<(SceneReflectionProbe, u64, usize, Vec<gana_core::CellCoord>)>,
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
}

pub struct StreamedProbeView<'a> {
    pub world: &'a gana_player::world::WorldPreview,
    pub output: [u32; 2],
}

pub struct GameProbeView<'a> {
    pub game: &'a gana_player::world::StreamedGame,
    pub scene: &'a Scene,
    pub output: [u32; 2],
}

struct ResidentProbeView<'a> {
    world: &'a gana_player::world::WorldPreview,
    scene: &'a Scene,
    generation: u64,
    output: [u32; 2],
}

impl PlayerReflectionProbe {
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
                    generation: view.world.residency_generation(),
                    output: view.output,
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
                    generation: view.game.scene_generation(),
                    output: view.output,
                },
                api,
                program,
                renderer,
                textures,
            )
        }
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
            return unsafe {
                self.update(view.scene, view.output, api, program, renderer, textures)
            };
        };
        let generation = view.generation;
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
            self.stream_schedule = StreamProbeSchedule::default();
            self.attempted = None;
            program.set_reflection_probe(None)?;
            return Ok(());
        }
        if !self
            .stream_schedule
            .observe(probe, resident, Instant::now())
        {
            return Ok(());
        }
        let resident = resident.clone();
        self.attempted = None;
        unsafe { self.update(view.scene, view.output, api, program, renderer, textures) }?;
        self.stream_schedule.complete(probe, &resident);
        Ok(())
    }

    /// Capture once when authored settings change. Failure leaves the regular
    /// environment active and is reported once until settings change.
    ///
    /// # Safety
    /// The player GL context must remain current through capture and cleanup.
    pub unsafe fn update(
        &mut self,
        scene: &Scene,
        output: [u32; 2],
        api: GlMaterialApi,
        program: &GlMaterialProgram,
        renderer: &mut GlSceneRenderer,
        textures: &mut GlTextureDevice,
    ) -> Result<(), String> {
        if self.attempted == scene.reflection_probe {
            return Ok(());
        }
        self.attempted = scene.reflection_probe;
        program.set_reflection_probe(None)?;
        let Some(settings) = scene.reflection_probe else {
            return Ok(());
        };
        let result: Result<(), String> = (|| {
            settings.validate()?;
            let mut max_side = 0;
            unsafe { gl::glGetIntegerv(0x0d33, &mut max_side) };
            if max_side <= 0 || settings.face_size * 3 > max_side as u32 {
                return Err("Reflection atlas exceeds the device texture size".into());
            }
            let probe = Rc::new(unsafe {
                GlReflectionProbe::new(target_api()?, settings.into(), 512 * 1024 * 1024)?
            });
            let capture_program = unsafe { GlMaterialProgram::new(api)? };
            let mut sky = None;
            let mut terrain = SceneTerrain::with_frame_budgets(64, 256, 1024)?;
            let mut lights = MaterialLightSelector::default();
            probe.capture(
                output,
                || {
                    let color = scene.lighting.environment.ground;
                    unsafe {
                        gl::glClearColor(color[0], color[1], color[2], 1.);
                        gl::glEnable(0x0b71);
                        gl::glClear(0x4100);
                    }
                    Ok(())
                },
                |_, camera| {
                    if scene.lighting.environment.background {
                        if sky.is_none() {
                            sky = Some(unsafe { GlSkyProgram::new(api)? });
                        }
                        let sky = sky.as_ref().expect("initialized sky");
                        unsafe {
                            gl::glDisable(0x0b71);
                            gl::glDepthMask(0);
                            let mut lighting = scene.lighting;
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
                    let frame = camera.scene_material_frame(scene, &mut lights)?;
                    let view = camera.terrain_view(settings.clip[1], 2., 256, 65536)?;
                    renderer.render_world(
                        scene,
                        &mut terrain,
                        view,
                        textures,
                        &capture_program,
                        &frame,
                    )?;
                    Ok(())
                },
            )?;
            program.set_reflection_probe(Some(probe))?;
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("Reflection probe capture unavailable: {error}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
