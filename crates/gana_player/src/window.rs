//! Windows presentation for the standalone runtime.
use crate::{gl, overlay, particles, GamePackage};
use gana_runtime::{
    CameraMode, CameraRig, GlMaterialProgram, GlSceneRenderer, GlTextureDevice, Listener,
    ListenerMotion, MaterialLightSelector, PlaySession, SceneTerrain,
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
            ShowWindow(hwnd, 5);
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

pub fn run(package: GamePackage, session: PlaySession, smoke: bool) -> Result<(), String> {
    run_inner(package, session, smoke, None, None)
}

pub fn run_streamed(
    package: GamePackage,
    session: PlaySession,
    game: gana_player::world::StreamedGame,
    smoke: bool,
    world_hlod: Option<&std::path::Path>,
) -> Result<(), String> {
    run_inner(package, session, smoke, Some(game), world_hlod)
}

fn run_inner(
    package: GamePackage,
    mut session: PlaySession,
    smoke: bool,
    mut game: Option<gana_player::world::StreamedGame>,
    world_hlod: Option<&std::path::Path>,
) -> Result<(), String> {
    let mut world_hlod = world_hlod
        .map(gana_runtime::WorldHlodBundle::open)
        .transpose()?;
    let mut streamed_hlod: Option<(gana_core::Scene, gana_runtime::HlodTree, u64, [f64; 3])> = None;
    let window = Window::new()?;
    // All GPU resources are released before the window's GL context.
    let result = unsafe {
        let _text = overlay::TextResources;
        if !gana_win32::ui_text::install_font() {
            return Err("Could not install player UI font".into());
        }
        let (buffers, draws, textures) = gl::draw_apis()?;
        let program = GlMaterialProgram::new(gl::material_api()?)?;
        let mut renderer =
            GlSceneRenderer::new(buffers, draws, 128 * 1024 * 1024, 64 * 1024 * 1024)?;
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
        let mut textures = GlTextureDevice::new(textures, 128 * 1024 * 1024);
        let mut terrain = SceneTerrain::new(32)?;
        let mut hlod = if package.hlod.is_empty() {
            None
        } else {
            Some(gana_runtime::HlodTree::new(&package.scene, &package.hlod)?)
        };
        let mut lights = MaterialLightSelector::default();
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
        let mut mouse = gana_win32::mouse_look::MouseLook::new(window.hwnd);
        let mut escape = EscapeLatch::default();
        let mut frames = 0;
        'render: loop {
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
                    0x0201 => {
                        session.ui_input(gana_runtime::UiInput::PointerDown(point()));
                    }
                    0x0202 => {
                        session.ui_input(gana_runtime::UiInput::PointerUp(point()));
                    }
                    0x0008 => {
                        session.ui_input(gana_runtime::UiInput::CancelPointer);
                        mouse.release();
                    }
                    0x0100 if (msg.lparam & (1 << 30)) == 0 && msg.wparam == 9 => {
                        session.ui_input(gana_runtime::UiInput::FocusNext);
                    }
                    0x0100 if (msg.lparam & (1 << 30)) == 0 && msg.wparam == 13 => {
                        session.ui_input(gana_runtime::UiInput::Activate);
                    }
                    0x0204 => {
                        mouse.capture(window.hwnd);
                    }
                    0x0205 => mouse.release(),
                    0x00ff => {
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
                session
                    .input()
                    .set_key(key, focused && GetAsyncKeyState(key as i32) < 0);
            }
            if !focused {
                mouse.release();
            }
            session.set_view_direction(yaw, pitch)?;
            let simulation_dt = if smoke { 1. / 60. } else { dt };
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
                        terrain = SceneTerrain::new(32)?;
                    }
                }
            }
            let ready = match &mut game {
                Some(game) => game.sync(&mut session)?,
                None => true,
            };
            if !ready {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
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
            let camera = session.render_camera(
                &rig,
                yaw,
                pitch,
                60f32.to_radians(),
                [width as u32, height as u32],
                [0.1, 2000.],
            )?;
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
            let frame = camera.scene_material_frame(session.scene(), &mut lights)?;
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
            // Terrain and meshes share the same runtime renderer and camera.
            let view = camera.terrain_view(500., 2., 16, 65536)?;
            if let (Some(game), Some(bundle)) = (&game, &mut world_hlod) {
                if session.graph_state().is_none() {
                    let generation = game.scene_generation();
                    let origin = game.origin().position();
                    if streamed_hlod
                        .as_ref()
                        .is_none_or(|(_, _, g, o)| *g != generation || *o != origin)
                    {
                        let (scene, tree) = game.prepare_hlod(&session, bundle)?;
                        streamed_hlod = Some((scene, tree, generation, origin));
                    }
                }
            }
            if let Some((scene, tree, _, _)) = streamed_hlod
                .as_mut()
                .filter(|_| session.graph_state().is_none())
            {
                scene.objects.clone_from(&session.scene().objects);
                scene.lighting.clone_from(&session.scene().lighting);
                let selection = tree.select(position)?;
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
            } else if let Some(tree) = hlod.as_mut().filter(|_| session.graph_state().is_none()) {
                let selection = tree.select(position)?;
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
            } else {
                if session.graph_state().is_some() {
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
            if let Some(renderer) = &mut vegetation {
                renderer.render_lit(
                    &mut session,
                    &[[f64::from(position[0]), f64::from(position[2])]],
                    |_, _| 1.,
                    &mut textures,
                    &program,
                    &frame,
                )?;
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
            if smoke && frames == 0 {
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
            }
            let error = glGetError();
            if error != 0 {
                return Err(format!("Player OpenGL error {error}"));
            }
            if SwapBuffers(window.dc) == 0 {
                return Err("Could not present player frame".into());
            }
            frames += 1;
            if smoke && frames >= 3 {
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
    use super::EscapeLatch;

    #[test]
    fn escape_requires_release_before_another_action() {
        let mut escape = EscapeLatch::default();
        assert!(!escape.pressed(false, true));
        assert!(escape.pressed(true, true));
        assert!(!escape.pressed(true, true));
        assert!(!escape.pressed(true, false));
        assert!(escape.pressed(true, true));
    }
}
