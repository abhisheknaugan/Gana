//! Windows presentation for the standalone runtime.
use crate::{
    frame_profile::FrameProfile,
    gl,
    lighting::PlayerLighting,
    overlay, particles,
    shadows::{PlayerShadows, ShadowSource},
    GamePackage,
};
use gana_player::streamed_hlod::{PreparedHlod, StreamedHlodWorker};
use gana_runtime::{
    CameraMode, CameraRig, GlMaterialProgram, GlSceneRenderer, GlTextureDevice, Listener,
    ListenerMotion, PlaySession, SceneTerrain,
};
use gana_win32::*;
use std::{ptr, time::Instant};

#[derive(Default)]
struct EscapeLatch(bool);

impl EscapeLatch {
    fn pressed(&mut self, focused: bool, down: bool) -> bool {
        let down = focused && down;
        let pressed = down && !self.0;
        self.0 = down;
        pressed
    }
}

fn profile_camera_offset(frame: usize, total: usize, offset: [f32; 2]) -> [f32; 3] {
    let fraction =
        frame.min(total.saturating_sub(1)) as f64 / total.saturating_sub(1).max(1) as f64;
    [
        (f64::from(offset[0]) * fraction) as f32,
        0.,
        (f64::from(offset[1]) * fraction) as f32,
    ]
}

#[cfg(test)]
mod profile_route_tests {
    use super::profile_camera_offset;

    #[test]
    fn traversal_includes_both_endpoints() {
        assert_eq!(profile_camera_offset(0, 5, [20., -8.]), [0., 0., 0.]);
        assert_eq!(profile_camera_offset(2, 5, [20., -8.]), [10., 0., -4.]);
        assert_eq!(profile_camera_offset(4, 5, [20., -8.]), [20., 0., -8.]);
        assert_eq!(profile_camera_offset(8, 5, [20., -8.]), [20., 0., -8.]);
    }
}

unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        0x0010 => {
            unsafe { PostQuitMessage(0) };
            0
        }
        0x0002 => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub(crate) struct Window {
    pub(crate) hwnd: Handle,
    pub(crate) dc: Handle,
    rc: Handle,
}
impl Window {
    pub(crate) fn new() -> Result<Self, String> {
        Self::create(true)
    }

    pub(crate) fn create(visible: bool) -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let name = wide("GanaPlayerWindow");
            let class = WndClass {
                style: 0x23,
                proc: Some(window_proc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: LoadCursorW(0, 32512usize as *const u16),
                background: 0,
                menu_name: ptr::null(),
                class_name: name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return Err("Could not register player window".into());
            }
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                wide("Gana Player").as_ptr(),
                0x00cf0000,
                i32::MIN,
                i32::MIN,
                1200,
                780,
                0,
                0,
                instance,
                ptr::null_mut(),
            );
            if hwnd == 0 {
                return Err("Could not create player window".into());
            }
            let dc = GetDC(hwnd);
            if dc == 0 {
                DestroyWindow(hwnd);
                return Err("Could not acquire player DC".into());
            }
            let mut format: PixelFormat = std::mem::zeroed();
            format.size = std::mem::size_of::<PixelFormat>() as u16;
            format.version = 1;
            format.flags = 0x25;
            format.pixel_type = 0;
            format.color_bits = 32;
            format.depth_bits = 24;
            format.stencil_bits = 8;
            let index = ChoosePixelFormat(dc, &format);
            if index == 0 || SetPixelFormat(dc, index, &format) == 0 {
                ReleaseDC(hwnd, dc);
                DestroyWindow(hwnd);
                return Err("Could not set player pixel format".into());
            }
            let rc = wglCreateContext(dc);
            if rc == 0 || wglMakeCurrent(dc, rc) == 0 {
                if rc != 0 {
                    wglDeleteContext(rc);
                }
                ReleaseDC(hwnd, dc);
                DestroyWindow(hwnd);
                return Err("Could not create player OpenGL context".into());
            }
            if visible {
                ShowWindow(hwnd, 5);
            }
            Ok(Self { hwnd, dc, rc })
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            wglMakeCurrent(0, 0);
            wglDeleteContext(self.rc);
            ReleaseDC(self.hwnd, self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}

pub fn run(
    package: GamePackage,
    session: PlaySession,
    smoke: bool,
    clustered: bool,
    profile_frames: Option<usize>,
    profile_traverse: Option<[f32; 2]>,
) -> Result<(), String> {
    run_inner(
        package,
        session,
        smoke,
        clustered,
        profile_frames,
        profile_traverse,
        None,
        None,
        false,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_streamed(
    package: GamePackage,
    session: PlaySession,
    game: gana_player::world::StreamedGame,
    smoke: bool,
    clustered: bool,
    profile_frames: Option<usize>,
    world_hlod: Option<&std::path::Path>,
    distant_hlod: bool,
    checkpoint: Option<(&std::path::Path, u128)>,
    layers: Option<gana_runtime::WorldChangeLayers>,
) -> Result<(), String> {
    run_inner(
        package,
        session,
        smoke,
        clustered,
        profile_frames,
        None,
        Some(game),
        world_hlod,
        distant_hlod,
        checkpoint,
        layers,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_inner(
    package: GamePackage,
    mut session: PlaySession,
    smoke: bool,
    clustered: bool,
    profile_frames: Option<usize>,
    profile_traverse: Option<[f32; 2]>,
    mut game: Option<gana_player::world::StreamedGame>,
    world_hlod: Option<&std::path::Path>,
    distant_hlod: bool,
    checkpoint: Option<(&std::path::Path, u128)>,
    mut layers: Option<gana_runtime::WorldChangeLayers>,
) -> Result<(), String> {
    let checkpoint = checkpoint
        .map(|(path, id)| {
            gana_runtime::SaveStore::new(path.to_path_buf(), 1).map(|store| (store, id))
        })
        .transpose()?;
    let mut checkpoint_history = gana_runtime::WorldChangeHistory::new(32)?;
    let smoke_slot = if smoke && checkpoint.is_some() {
        Some(format!(
            "smoke-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
        ))
    } else {
        None
    };
    let mut smoke_checkpoint_saved = false;
    let mut smoke_checkpoint_loaded = false;
    let mut smoke_geometry_checked = false;
    let world_hlod = world_hlod.map(StreamedHlodWorker::open).transpose()?;
    let mut streamed_hlod: Option<PreparedHlod> = None;
    let mut requested_hlod = None;
    let mut smoke_hlod_selected = false;
    let mut smoke_distant_visible = false;
    let mut smoke_cross_visible = false;
    let window = Window::new()?;
    // All GPU resources are released before the window's GL context.
    let result = unsafe {
        let _text = overlay::TextResources;
        if !gana_win32::ui_text::install_font() {
            return Err("Could not install player UI font".into());
        }
        let (buffers, draws, textures) = gl::draw_apis()?;
        let material_api = gl::material_api()?;
        let mut program = GlMaterialProgram::new(material_api)?;
        let mut reflection_probe = crate::reflection_probe::PlayerReflectionProbe::default();
        let mut sky_program = None;
        let mut shadows =
            PlayerShadows::new(gl::shadow_api()?, textures, buffers, draws, material_api)?;
        let mut renderer =
            GlSceneRenderer::new(buffers, draws, 128 * 1024 * 1024, 64 * 1024 * 1024)?;
        renderer.set_mesh_retention(gana_runtime::GlSceneMeshRetention::VisibleBatches);
        let mut vegetation = if package.scene.vegetation_profile.is_some() {
            Some(gana_runtime::GlVegetationRenderer::new(
                buffers,
                draws,
                64 * 1024 * 1024,
                64 * 1024 * 1024,
            )?)
        } else {
            None
        };
        let mut particles = if package.scene.particle_emitters.is_empty() {
            None
        } else {
            Some((
                gana_runtime::SceneParticles::new(&package.scene)?,
                particles::ParticleSprites::new()?,
            ))
        };
        let texture_api = textures;
        let mut textures = GlTextureDevice::new(texture_api, 128 * 1024 * 1024);
        let mut streamed_virtual = game.as_ref().map(|game| {
            crate::streamed_virtual_textures::StreamedVirtualTextures::new(
                game.world_root(),
                texture_api,
            )
        });
        let mut virtual_textures = if game.is_some()
            || session.scene().virtual_texture_bindings.is_empty()
        {
            None
        } else {
            let mut max_side = 0;
            glGetIntegerv(0x0d33, &mut max_side);
            let config = gana_runtime::GlVirtualTextureConfig {
                max_texture_side: u32::try_from(max_side)
                    .map_err(|_| "Invalid OpenGL texture limit")?,
                ..Default::default()
            }
            .fit_atlases(
                package.virtual_textures.values().map(|source| {
                    (
                        gana_core::VirtualTextureSource::dimensions(source.as_ref()).2,
                        gana_core::VirtualTextureSource::usage(source.as_ref()),
                    )
                }),
                package.virtual_textures.len(),
            )?;
            Some(gana_runtime::GlSceneVirtualTextures::new(
                texture_api,
                gl::virtual_sub_image()?,
                config,
                session.scene(),
                |path| {
                    package
                        .virtual_textures
                        .get(path)
                        .cloned()
                        .map(|source| source as std::sync::Arc<dyn gana_core::VirtualTextureSource>)
                        .ok_or_else(|| format!("Missing packaged virtual texture {path}"))
                },
            )?)
        };
        let mut terrain = SceneTerrain::with_frame_budgets(32, 16, 64)?;
        let mut hlod = if package.hlod.is_empty() {
            None
        } else {
            Some(gana_runtime::HlodTree::new(&package.scene, &package.hlod)?)
        };
        let mut lights = PlayerLighting::new(&mut program, clustered);
        let mut profile = FrameProfile::new(profile_frames)?;
        if let Some(textures) = &mut virtual_textures {
            textures.set_profiling(profile.is_some());
        }
        let (mut yaw, mut pitch) = package
            .scene
            .player_start
            .map_or((0., 0.), |s| (s.yaw, s.pitch));
        let mut audio =
            if package.scene.audio_emitters.is_empty() && package.scene.audio_zones.is_empty() {
                None
            } else if game.is_some() {
                Some(gana_win32::audio_output::SceneOutput::start_streamed(
                    session.scene(),
                )?)
            } else {
                Some(gana_win32::audio_output::SceneOutput::start(
                    session.scene(),
                )?)
            };
        let mut presentation_generation = game.as_ref().map(|g| g.scene_generation());
        let mut listener_motion = ListenerMotion::default();
        let mut last = Instant::now();
        let weather_start = last;
        let mut mouse = gana_win32::mouse_look::MouseLook::new(window.hwnd);
        let mut escape = EscapeLatch::default();
        let mut save_key = EscapeLatch::default();
        let mut load_key = EscapeLatch::default();
        let mut checkpoint_notice: Option<Instant> = None;
        let mut reset_presentation = false;
        let default_title = if checkpoint.is_some() {
            "Gana Player | F5 Save | F9 Load"
        } else {
            "Gana Player"
        };
        SetWindowTextW(window.hwnd, wide(default_title).as_ptr());
        let mut frames = 0;
        let mut virtual_pages_uploaded = 0usize;
        let mut reported_virtual_errors = std::collections::BTreeSet::new();
        let smoke_hlod_deadline = Instant::now() + std::time::Duration::from_secs(15);
        'render: loop {
            if let Some(profile) = &mut profile {
                profile.start_cycle();
            }
            let mut msg = Msg::default();
            while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
                if msg.message == 0x0012 {
                    break 'render;
                }
                let point = || {
                    [
                        (msg.lparam as u16 as i16) as f32,
                        ((msg.lparam >> 16) as u16 as i16) as f32,
                    ]
                };
                match msg.message {
                    0x0201 if profile_traverse.is_none() => {
                        session.ui_input(gana_runtime::UiInput::PointerDown(point()));
                    }
                    0x0202 if profile_traverse.is_none() => {
                        session.ui_input(gana_runtime::UiInput::PointerUp(point()));
                    }
                    0x0008 => {
                        session.ui_input(gana_runtime::UiInput::CancelPointer);
                        mouse.release();
                    }
                    0x0100
                        if profile_traverse.is_none()
                            && (msg.lparam & (1 << 30)) == 0
                            && msg.wparam == 9 =>
                    {
                        session.ui_input(gana_runtime::UiInput::FocusNext);
                    }
                    0x0100
                        if profile_traverse.is_none()
                            && (msg.lparam & (1 << 30)) == 0
                            && msg.wparam == 13 =>
                    {
                        session.ui_input(gana_runtime::UiInput::Activate);
                    }
                    0x0204 if profile_traverse.is_none() => {
                        mouse.capture(window.hwnd);
                    }
                    0x0205 => mouse.release(),
                    0x00ff if profile_traverse.is_none() => {
                        if let Some([dx, dy]) = mouse.delta(msg.lparam) {
                            yaw += dx * 0.003;
                            pitch = (pitch - dy * 0.003).clamp(-1.55, 1.55);
                        }
                    }
                    _ => {}
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            let dt = (now - last).as_secs_f64().min(0.1);
            last = now;
            let focused = GetForegroundWindow() == window.hwnd;
            if escape.pressed(focused, focused && GetAsyncKeyState(27) < 0) {
                if session.cinematic_pose()?.is_some() {
                    session.stop_cinematic();
                } else {
                    break;
                }
            }
            for key in [65, 68, 87, 83, 32, 69] {
                session.input().set_key(
                    key,
                    focused && profile_traverse.is_none() && GetAsyncKeyState(key as i32) < 0,
                );
            }
            if !focused {
                mouse.release();
            }
            session.set_view_direction(yaw, pitch)?;
            let simulation_dt = if smoke || profile_traverse.is_some() {
                1. / 60.
            } else {
                dt
            };
            if let Some(game) = &mut game {
                if game.needs_rebase(&session)? {
                    let effects = particles.as_mut().map(|(effects, _)| effects);
                    let shifted = if let Some(output) = &audio {
                        output.with_scene_audio(|audio| {
                            game.rebase_at_character(
                                &mut session,
                                effects,
                                Some(audio),
                                Some(&mut listener_motion),
                            )
                        })?
                    } else {
                        game.rebase_at_character(
                            &mut session,
                            effects,
                            None,
                            Some(&mut listener_motion),
                        )?
                    };
                    if shifted.is_some() {
                        terrain = SceneTerrain::with_frame_budgets(32, 16, 64)?;
                    }
                }
            }
            let ready = match (&mut game, &mut profile) {
                (Some(game), Some(profile)) => {
                    profile.measure_residency(|| game.sync(&mut session))?
                }
                (Some(game), None) => game.sync(&mut session)?,
                (None, _) => true,
            };
            if !ready {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            if let Some((store, world_id)) = &checkpoint {
                if let Some(game) = &mut game {
                    let save = if smoke {
                        !smoke_checkpoint_saved
                    } else {
                        save_key.pressed(focused, GetAsyncKeyState(0x74) < 0)
                    };
                    let load = if smoke {
                        smoke_checkpoint_saved && !smoke_checkpoint_loaded
                    } else {
                        load_key.pressed(focused, GetAsyncKeyState(0x78) < 0)
                    };
                    if save || load {
                        let slot = smoke_slot.as_deref().unwrap_or("quick");
                        let result = if save {
                            if let Some(layers) = &layers {
                                game.save_checkpoint_with_layers(
                                    &mut session,
                                    store,
                                    slot,
                                    *world_id,
                                    layers,
                                )
                            } else {
                                game.save_checkpoint(&mut session, store, slot, *world_id)
                            }
                        } else {
                            let effects = particles.as_mut().map(|(effects, _)| effects);
                            let restore = |audio: Option<&mut gana_runtime::SceneAudio>| {
                                game.load_checkpoint_with_layers_and_effects(
                                    &mut session,
                                    store,
                                    slot,
                                    *world_id,
                                    gana_runtime::SaveRecovery::PrimaryOnly,
                                    &mut checkpoint_history,
                                    &mut layers,
                                    None,
                                    gana_player::world::CheckpointEffects {
                                        particles: effects,
                                        audio,
                                        listener_motion: Some(&mut listener_motion),
                                    },
                                )
                                .map(|_| ())
                            };
                            if let Some(output) = &audio {
                                output.with_scene_audio(|audio| restore(Some(audio)))
                            } else {
                                restore(None)
                            }
                        };
                        if smoke {
                            if let Err(error) = &result {
                                return Err(format!("Checkpoint smoke failed: {error}"));
                            }
                            if save {
                                smoke_checkpoint_saved = true;
                            } else {
                                smoke_checkpoint_loaded = true;
                            }
                        }
                        let notice = match result {
                            Ok(()) if !save => {
                                let (restored_yaw, restored_pitch) = session.view_direction();
                                if let Some(value) = restored_yaw {
                                    yaw = value;
                                }
                                pitch = restored_pitch;
                                reset_presentation = true;
                                presentation_generation = None;
                                streamed_hlod = None;
                                requested_hlod = None;
                                if let Some(worker) = &world_hlod {
                                    worker.cancel()?;
                                }
                                terrain = SceneTerrain::with_frame_budgets(32, 16, 64)?;
                                listener_motion = ListenerMotion::default();
                                if let Some(output) = &audio {
                                    output.set_paused(true);
                                }
                                "Checkpoint loaded".to_owned()
                            }
                            Ok(()) => "Checkpoint saved".to_owned(),
                            Err(error) => {
                                eprintln!("Checkpoint operation failed: {error}");
                                "Checkpoint operation failed".to_owned()
                            }
                        };
                        SetWindowTextW(
                            window.hwnd,
                            wide(&format!("Gana Player | {notice}")).as_ptr(),
                        );
                        checkpoint_notice = Some(Instant::now());
                        if reset_presentation {
                            continue;
                        }
                    }
                }
            }
            if checkpoint_notice.is_some_and(|time| time.elapsed().as_secs() >= 4) {
                SetWindowTextW(window.hwnd, wide(default_title).as_ptr());
                checkpoint_notice = None;
            }
            if reset_presentation {
                particles = if session.scene().particle_emitters.is_empty() {
                    None
                } else {
                    Some((
                        gana_runtime::SceneParticles::new(session.scene())?,
                        particles::ParticleSprites::new()?,
                    ))
                };
                if session.scene().audio_emitters.is_empty()
                    && session.scene().audio_zones.is_empty()
                {
                    audio = None;
                } else if let Some(output) = &audio {
                    output.with_scene_audio(|audio| {
                        *audio = gana_runtime::SceneAudio::new_streamed(session.scene(), 48_000)?;
                        Ok(())
                    })?;
                    output.set_paused(false);
                } else {
                    audio = Some(gana_win32::audio_output::SceneOutput::start_streamed(
                        session.scene(),
                    )?);
                }
                reset_presentation = false;
            }
            if let Some(game) = &game {
                let generation = Some(game.scene_generation());
                if generation != presentation_generation {
                    if let Some(output) = &audio {
                        output.sync_resident(session.scene())?;
                    } else if !session.scene().audio_emitters.is_empty()
                        || !session.scene().audio_zones.is_empty()
                    {
                        audio = Some(gana_win32::audio_output::SceneOutput::start_streamed(
                            session.scene(),
                        )?);
                    }
                    if let Some((effects, _)) = &mut particles {
                        effects.sync_resident(session.scene())?;
                    } else if !session.scene().particle_emitters.is_empty() {
                        particles = Some((
                            gana_runtime::SceneParticles::new(session.scene())?,
                            particles::ParticleSprites::new()?,
                        ));
                    }
                    presentation_generation = generation;
                }
            }
            session.advance(simulation_dt)?;
            if let Some((effects, _)) = &mut particles {
                effects.advance(session.scene(), simulation_dt)?;
            }

            session.drain_graph_signals();
            session.drain_trigger_events();
            let interactions = session.drain_audio_interactions();
            session.drain_cinematic_events();
            if let Some(behavior) = session.scene_behaviors_mut() {
                behavior.service_standalone_actions();
            }
            if let Some(game) = &game {
                if !game.presentation_ready(&session)? {
                    continue;
                }
            }
            let mut rect = Rect::default();
            if GetClientRect(window.hwnd, &mut rect) == 0 {
                return Err("Could not read player window size".into());
            }
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            if width <= 0 || height <= 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            let rig = CameraRig {
                mode: if session.scene().scene_camera.is_some() {
                    CameraMode::Scene
                } else {
                    CameraMode::FirstPerson
                },
                ..CameraRig::default()
            };
            let mut camera = session.render_camera(
                &rig,
                yaw,
                pitch,
                60f32.to_radians(),
                [width as u32, height as u32],
                [0.1, 2000.],
            )?;
            if let (Some(offset), Some(total)) = (profile_traverse, profile_frames) {
                camera = camera.translated(profile_camera_offset(frames, total, offset))?;
            }
            let position = camera.terrain_view(500., 2., 16, 65536)?.camera;
            if let Some(output) = &audio {
                let forward = camera.forward();
                let length = forward[0].hypot(forward[2]);
                let right = if length > 1e-6 {
                    [forward[2] / length, 0., -forward[0] / length]
                } else {
                    [1., 0., 0.]
                };
                let listener = Listener {
                    position,
                    velocity: listener_motion.sample(position, dt as f32),
                    right,
                };
                output.check()?;
                output.update(
                    listener,
                    &interactions,
                    Some(session.scene()),
                    dt as f32,
                    false,
                )?;
            }
            if let Some(profile) = &mut profile {
                profile.begin()?;
            }
            if let Some(streamed) = &mut streamed_virtual {
                streamed.update(session.scene(), &mut virtual_textures, profile.is_some())?;
            }
            let hour = 12. + weather_start.elapsed().as_secs_f64() / 60.;
            if let Some(game) = &game {
                reflection_probe.update_game_streamed(
                    crate::reflection_probe::GameProbeView {
                        game,
                        scene: session.scene(),
                        output: [width as u32, height as u32],
                    },
                    material_api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )?;
            } else {
                reflection_probe.update(
                    session.scene(),
                    [width as u32, height as u32],
                    material_api,
                    &program,
                    &mut renderer,
                    &mut textures,
                )?;
            }
            let frame = lights.frame(camera, session.scene(), &mut program, hour)?;
            if smoke && frames == 0 {
                println!("Player lighting: {}", lights.description());
            }
            textures.begin_frame();
            let shadow = match &mut profile {
                Some(profile) => profile.measure_shadow(|| {
                    shadows.render_with_virtual(
                        ShadowSource::Session(&mut session),
                        camera,
                        &frame,
                        &mut textures,
                        virtual_textures.as_mut(),
                    )
                })?,
                None => shadows.render_with_virtual(
                    ShadowSource::Session(&mut session),
                    camera,
                    &frame,
                    &mut textures,
                    virtual_textures.as_mut(),
                )?,
            };
            if smoke && frames == 0 {
                let (ready, before) = shadows.cache_status();
                if ready {
                    shadows.render_with_virtual(
                        ShadowSource::Session(&mut session),
                        camera,
                        &frame,
                        &mut textures,
                        virtual_textures.as_mut(),
                    )?;
                    if shadows.cache_status().1 != before + 1 {
                        return Err("Stable shadow map was not reused".into());
                    }
                    println!("Player shadow cache reuse verified");
                }
            }
            program.set_directional_shadow(shadow);
            glViewport(0, 0, width, height);
            let sky = session.scene().lighting.environment.sky;
            glClearColor(
                sky[0].clamp(0., 1.),
                sky[1].clamp(0., 1.),
                sky[2].clamp(0., 1.),
                1.,
            );
            glEnable(0x0b71);
            glClear(0x4000 | 0x0100);
            gl::draw_sky(
                &mut sky_program,
                material_api,
                camera,
                session.scene().lighting_at_hour(hour)?,
            )?;
            // Terrain and meshes share the same runtime renderer and camera.
            let view = camera.terrain_view(500., 2., 16, 65536)?;
            if let (Some(game), Some(worker)) = (&game, &world_hlod) {
                if session.graph_state().is_none() {
                    let key = if distant_hlod {
                        game.hlod_key_for_view(position)?
                    } else {
                        game.hlod_key()
                    };
                    if requested_hlod != Some(key) {
                        if streamed_hlod.as_ref().is_some_and(|old| {
                            old.key.generation != key.generation
                                || old.key.origin != key.origin
                                || old.key.distant.map(|d| d.changes_generation)
                                    != key.distant.map(|d| d.changes_generation)
                        }) {
                            streamed_hlod = None;
                        }
                        if distant_hlod {
                            worker.request_distant(game, &session, position)?;
                        } else {
                            worker.request(game, &session)?;
                        }
                        requested_hlod = Some(key);
                    }
                    {
                        match worker.poll() {
                            Ok(Some(prepared)) if prepared.key == key => {
                                for (cell, error) in &prepared.distant_errors {
                                    eprintln!(
                                        "Distant HLOD cell ({}, {}): {error}",
                                        cell.x, cell.z
                                    );
                                }
                                streamed_hlod = Some(prepared)
                            }
                            Ok(_) => (),
                            Err(error) if smoke => {
                                return Err(format!("Streamed HLOD smoke failed: {error}"))
                            }
                            Err(error) => eprintln!(
                                "Streamed HLOD unavailable, rendering source geometry: {error}"
                            ),
                        }
                    }
                } else if requested_hlod.take().is_some() {
                    streamed_hlod = None;
                    worker.cancel()?;
                }
            }
            let mut virtual_frame = gana_runtime::GlVirtualTextureFrame::default();
            if let Some(PreparedHlod {
                scene,
                tree,
                distant_objects,
                ..
            }) = streamed_hlod
                .as_mut()
                .filter(|_| session.graph_state().is_none())
            {
                scene.objects.clone_from(&session.scene().objects);
                scene.objects.extend(distant_objects.iter().cloned());
                scene.lighting.clone_from(&session.scene().lighting);
                scene
                    .virtual_texture_bindings
                    .clone_from(&session.scene().virtual_texture_bindings);
                let selection = tree.select(position)?;
                if smoke && !selection.proxies.is_empty() {
                    smoke_hlod_selected = true;
                }
                if let Some(virtual_textures) = &mut virtual_textures {
                    let (_, _, streaming) = renderer.render_world_virtual(
                        scene,
                        &mut terrain,
                        gana_runtime::GlVirtualWorldView {
                            terrain: view,
                            material: &frame,
                            selection: Some(&selection),
                            viewport: Some([width as u32, height as u32]),
                        },
                        &mut gana_runtime::GlWorldVirtualBindings {
                            textures: &mut textures,
                            virtual_textures,
                        },
                        &program,
                        |_| true,
                    )?;
                    virtual_pages_uploaded += streaming.uploaded;
                    virtual_frame = streaming;
                } else {
                    renderer.render_world_hlod(
                        scene,
                        &mut terrain,
                        gana_runtime::GlHlodWorldView {
                            terrain: view,
                            selection: &selection,
                            material: &frame,
                        },
                        &mut textures,
                        &program,
                    )?;
                }
                if smoke && !distant_objects.is_empty() {
                    let frustum =
                        gana_runtime::ViewFrustum::from_view_projection(view.view_projection)?;
                    for object in distant_objects {
                        let visible =
                            object
                                .mesh
                                .and_then(|id| scene.asset(id))
                                .is_some_and(|asset| {
                                    frustum.intersects_bounds(
                                        asset.mesh.bounds(),
                                        gana_core::Affine::from_transform(&object.transform),
                                    )
                                });
                        smoke_distant_visible |= visible;
                        smoke_cross_visible |= visible && object.name.starts_with("Distant region");
                    }
                }
            } else if let Some(tree) = hlod.as_mut().filter(|_| session.graph_state().is_none()) {
                let selection = tree.select(position)?;
                if let Some(virtual_textures) = &mut virtual_textures {
                    let (_, _, streaming) = renderer.render_world_virtual(
                        session.scene(),
                        &mut terrain,
                        gana_runtime::GlVirtualWorldView {
                            terrain: view,
                            material: &frame,
                            selection: Some(&selection),
                            viewport: Some([width as u32, height as u32]),
                        },
                        &mut gana_runtime::GlWorldVirtualBindings {
                            textures: &mut textures,
                            virtual_textures,
                        },
                        &program,
                        |_| true,
                    )?;
                    virtual_pages_uploaded += streaming.uploaded;
                    virtual_frame = streaming;
                } else {
                    renderer.render_world_hlod(
                        session.scene(),
                        &mut terrain,
                        gana_runtime::GlHlodWorldView {
                            terrain: view,
                            selection: &selection,
                            material: &frame,
                        },
                        &mut textures,
                        &program,
                    )?;
                }
            } else {
                if let Some(virtual_textures) = &mut virtual_textures {
                    let (_, _, streaming) = renderer.render_world_virtual(
                        session.scene(),
                        &mut terrain,
                        gana_runtime::GlVirtualWorldView {
                            terrain: view,
                            material: &frame,
                            selection: None,
                            viewport: Some([width as u32, height as u32]),
                        },
                        &mut gana_runtime::GlWorldVirtualBindings {
                            textures: &mut textures,
                            virtual_textures,
                        },
                        &program,
                        |id| session.object_visible(id),
                    )?;
                    virtual_pages_uploaded += streaming.uploaded;
                    virtual_frame = streaming;
                } else if session.graph_state().is_some() {
                    renderer.render_world_filtered(
                        session.scene(),
                        &mut terrain,
                        gana_runtime::GlWorldView {
                            terrain: view,
                            material: &frame,
                        },
                        &mut textures,
                        &program,
                        |id| session.object_visible(id),
                    )?;
                } else {
                    renderer.render_world(
                        session.scene(),
                        &mut terrain,
                        view,
                        &mut textures,
                        &program,
                        &frame,
                    )?;
                }
            }
            if let (Some(profile), Some(textures)) = (&mut profile, &virtual_textures) {
                profile.record_virtual_textures(virtual_frame, textures.memory());
            }
            if let Some(profile) = &mut profile {
                profile.record_texture_memory(textures.memory());
            }
            if let Some(virtual_textures) = &virtual_textures {
                let errors = virtual_textures.errors();
                reported_virtual_errors.retain(|page| errors.contains_key(page));
                for (page, error) in errors {
                    if reported_virtual_errors.insert(*page) {
                        eprintln!(
                            "Virtual texture page {page:?} failed, using its fallback: {error}"
                        );
                    }
                }
            }
            if let Some(renderer) = &mut vegetation {
                let mut render = || {
                    renderer.render_lit(
                        &mut session,
                        &[[f64::from(position[0]), f64::from(position[2])]],
                        |_, _| 1.,
                        &mut textures,
                        &program,
                        &frame,
                    )
                };
                let vegetation_frame = match &mut profile {
                    Some(profile) => profile.measure_vegetation(render)?,
                    None => render()?,
                };
                if let (Some(profile), Some(frame)) = (&mut profile, &vegetation_frame) {
                    profile.record_vegetation(frame);
                }
            }
            if let Some((effects, sprites)) = &mut particles {
                sprites.render(effects, session.scene(), camera, &mut textures)?;
            }
            if let Some(ui) = session.ui_mut() {
                ui.layout(width as f32, height as f32)?;
            }
            if let Some(ui) = session.ui() {
                overlay::draw(session.scene(), ui.draws(), &mut textures, width, height)?;
            }
            if smoke && frames == 0 {
                let memory = shadows.gpu_memory(
                    &renderer,
                    vegetation.as_ref(),
                    &textures,
                    lights.payload_bytes(),
                );
                let virtual_bytes = virtual_textures
                    .as_ref()
                    .map_or(0, |textures| textures.memory().total());
                println!(
                    "Player GPU payload: {} bytes",
                    memory.total().saturating_add(virtual_bytes)
                );
            }
            if smoke && (game.is_none() || session.ui().is_some()) && frames == 0 {
                let mut ui_pixel = [0u8; 4];
                glReadPixels(
                    30,
                    height - 30,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    ui_pixel.as_mut_ptr().cast(),
                );
                if ui_pixel[0] < 200 || ui_pixel[1] > 50 || ui_pixel[2] > 50 {
                    return Err(format!("Player UI smoke pixel was {ui_pixel:?}"));
                }
                session.ui_input(gana_runtime::UiInput::PointerDown([30., 30.]));
                if session.ui_input(gana_runtime::UiInput::PointerUp([30., 30.]))
                    != Some(gana_runtime::UiEvent::Click(2))
                {
                    return Err("Player UI smoke button did not receive input".into());
                }
            }
            if smoke
                && !smoke_geometry_checked
                && terrain.surface_deferred_objects() == 0
                && terrain.pending_seam_objects() == 0
            {
                let mut center = [0u8; 4];
                let mut corner = [0u8; 4];
                glReadPixels(
                    width / 2,
                    height / 2,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    center.as_mut_ptr().cast(),
                );
                glReadPixels(1, 1, 1, 1, 0x1908, 0x1401, corner.as_mut_ptr().cast());
                if center == corner {
                    return Err("Player smoke scene did not render visible geometry".into());
                }
                smoke_geometry_checked = true;
            }
            if let Some(profile) = &mut profile {
                profile.end()?;
            }
            let error = glGetError();
            if error != 0 {
                return Err(format!("Player OpenGL error {error}"));
            }
            if SwapBuffers(window.dc) == 0 {
                return Err("Could not present player frame".into());
            }
            frames += 1;
            if let Some(profile) = &mut profile {
                profile.presented()?;
                if profile.complete() {
                    profile.report(
                        game.as_ref().map(|game| game.stream_metrics()),
                        shadows.cache_counts(),
                    )?;
                    break 'render;
                }
            }
            if smoke && frames >= 3 {
                if !session.scene().virtual_texture_bindings.is_empty()
                    && virtual_pages_uploaded == 0
                {
                    if Instant::now() >= smoke_hlod_deadline {
                        return Err("Timed out waiting for virtual texture page streaming".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                if virtual_textures.is_some() {
                    println!("Player virtual texture streaming verified");
                }
                if !smoke_geometry_checked
                    || terrain.surface_deferred_objects() > 0
                    || terrain.pending_seam_objects() > 0
                {
                    if Instant::now() >= smoke_hlod_deadline {
                        return Err("Timed out waiting for terrain preparation".into());
                    }
                    continue;
                }
                if world_hlod.is_some()
                    && session.graph_state().is_none()
                    && streamed_hlod.is_none()
                {
                    if Instant::now() >= smoke_hlod_deadline {
                        return Err("Timed out waiting for streamed HLOD smoke".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                if streamed_hlod.is_some() {
                    println!("Streamed HLOD background preparation smoke passed");
                    if smoke_distant_visible {
                        println!("Distant HLOD scenery smoke passed");
                    }
                    if smoke_cross_visible {
                        println!("Cross-cell HLOD scenery smoke passed");
                    }
                    if smoke_hlod_selected {
                        println!("Streamed HLOD proxy selection smoke passed");
                    }
                }
                if checkpoint.is_some() {
                    if !smoke_checkpoint_loaded {
                        return Err("Checkpoint smoke did not restore".into());
                    }
                    println!("Streamed checkpoint smoke passed");
                }
                if game.is_some() {
                    println!("Streamed gameplay viewport smoke passed: {frames} frames, error 0");
                } else {
                    println!("Player viewport smoke test -- {frames} frames, error 0");
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(())
    };
    drop(window);
    result
}

#[cfg(test)]
mod tests {
    use super::{EscapeLatch, Window};

    #[test]
    fn escape_requires_release_before_another_action() {
        let mut escape = EscapeLatch::default();
        assert!(!escape.pressed(false, true));
        assert!(escape.pressed(true, true));
        assert!(!escape.pressed(true, true));
        assert!(!escape.pressed(true, false));
        assert!(escape.pressed(true, true));
    }

    #[test]
    #[ignore = "Requires a Windows OpenGL driver and desktop session"]
    fn hidden_sky_render_tracks_camera_sun_and_exposure() {
        use gana_runtime::{CameraPose, RenderCamera};
        use gana_win32::{glClear, glClearColor, glGetError, glReadPixels, glViewport};

        let _window = Window::create(false).unwrap();
        unsafe {
            let api = crate::gl::material_api().unwrap();
            let mut sky = None;
            let mut light = gana_core::SceneLighting::default();
            light.environment.background = true;
            light.direction = [0., 0., 1.];
            glViewport(0, 0, 128, 128);
            let camera = |forward| {
                RenderCamera::from_pose(
                    CameraPose {
                        position: [0.; 3],
                        forward,
                    },
                    60f32.to_radians(),
                    [128, 128],
                    [0.1, 1000.],
                )
                .unwrap()
            };
            let mut sample = |forward, exposure| {
                light.exposure = exposure;
                glClearColor(0., 0., 0., 1.);
                glClear(0x4000 | 0x0100);
                crate::gl::draw_sky(&mut sky, api, camera(forward), light).unwrap();
                let mut pixel = [0u8; 4];
                glReadPixels(64, 64, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
                assert_eq!(glGetError(), 0);
                pixel
            };
            let sun = sample([0., 0., 1.], 0.);
            let away = sample([0., 0., -1.], 0.);
            let dim = sample([0., 0., 1.], -3.);
            assert!(
                u16::from(sun[0]) + u16::from(sun[1]) > u16::from(away[0]) + u16::from(away[1])
            );
            assert!(dim[0] < sun[0]);
        }
    }
}
