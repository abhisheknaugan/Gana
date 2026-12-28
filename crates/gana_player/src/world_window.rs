//! Read-only streamed world flythrough for Windows.
use crate::{
    frame_profile::FrameProfile,
    gl,
    lighting::PlayerLighting,
    shadows::{PlayerShadows, ShadowSource},
    window::Window,
};
use gana_player::world::WorldPreview;
use gana_runtime::{
    CameraPose, GlMaterialProgram, GlSceneRenderer, GlTextureDevice, RenderCamera, SceneTerrain,
};
use gana_win32::*;
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub fn run(
    path: &Path,
    observer: Option<[f64; 2]>,
    smoke: bool,
    clustered: bool,
    profile_frames: Option<usize>,
) -> Result<(), String> {
    let mut world = WorldPreview::open(path)?;
    let mut position = world.start_position();
    if position.iter().any(|v| !v.is_finite() || v.abs() > 1e7) {
        return Err("World start exceeds local f32 range".into());
    }
    if let Some([x, z]) = observer {
        if x.abs() > 1e7 || z.abs() > 1e7 {
            return Err("Preview position exceeds local f32 range".into());
        }
        position[0] = x as f32;
        position[2] = z as f32;
    }
    let window = Window::new()?;
    let result = unsafe {
        let (buffers, draws, textures) = gl::draw_apis()?;
        let mut streamed_virtual =
            crate::streamed_virtual_textures::StreamedVirtualTextures::new(world.root(), textures);
        let mut virtual_textures = None;
        let material_api = gl::material_api()?;
        let mut program = GlMaterialProgram::new(material_api)?;
        let mut reflection_probe = crate::reflection_probe::PlayerReflectionProbe::default();
        let mut sky_program = None;
        let mut shadows =
            PlayerShadows::new(gl::shadow_api()?, textures, buffers, draws, material_api)?;
        let mut renderer =
            GlSceneRenderer::new(buffers, draws, 128 * 1024 * 1024, 64 * 1024 * 1024)?;
        renderer.set_mesh_retention(gana_runtime::GlSceneMeshRetention::VisibleBatches);
        let mut textures = GlTextureDevice::new(textures, 128 * 1024 * 1024);
        let mut terrain = SceneTerrain::with_frame_budgets(32, 16, 64)?;
        let mut lights = PlayerLighting::new(&mut program, clustered);
        let mut profile = FrameProfile::new(profile_frames)?;
        let mut mouse = gana_win32::mouse_look::MouseLook::new(window.hwnd);
        let (mut yaw, mut pitch) = world
            .scene()
            .player_start
            .map_or((0., 0.), |s| (s.yaw, s.pitch));
        let start = Instant::now();
        let mut last = start;
        let mut last_title = start;
        let mut loaded_frames = 0;
        'render: loop {
            if let Some(profile) = &mut profile {
                profile.start_cycle();
            }
            let mut msg = Msg::default();
            while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
                match msg.message {
                    0x0012 => break 'render,
                    0x0204 => {
                        mouse.capture(window.hwnd);
                    }
                    0x0205 | 0x0008 => mouse.release(),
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
            let dt = (now - last).as_secs_f32().min(0.1);
            last = now;
            let focused = GetForegroundWindow() == window.hwnd;
            if focused && GetAsyncKeyState(27) < 0 {
                break;
            }
            if !focused {
                mouse.release();
            }
            if focused && !smoke {
                let key = |k| if GetAsyncKeyState(k) < 0 { 1. } else { 0. };
                let x: f32 = key(68) - key(65);
                let z: f32 = key(87) - key(83);
                let vertical = key(32) - key(17);
                let length = x.hypot(z).max(1.);
                let (sy, cy) = yaw.sin_cos();
                let speed = if key(16) > 0. { 100. } else { 20. };
                position[0] += (cy * x / length + sy * z / length) * speed * dt;
                position[2] += (-sy * x / length + cy * z / length) * speed * dt;
                position[1] += vertical * speed * dt;
                if position.iter().any(|v| !v.is_finite() || v.abs() > 1e7) {
                    return Err("Preview position exceeds local f32 range".into());
                }
            }
            let observer = [f64::from(position[0]), f64::from(position[2])];
            match &mut profile {
                Some(profile) => profile.measure_residency(|| world.update(observer))?,
                None => world.update(observer)?,
            };
            let diagnostics = world.diagnostics();
            if smoke && start.elapsed() > Duration::from_secs(15) {
                return Err("World preview did not load a cell within 15 seconds".into());
            }
            let mut rect = Rect::default();
            if GetClientRect(window.hwnd, &mut rect) == 0 {
                return Err("Could not read preview size".into());
            }
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            if width <= 0 || height <= 0 {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            let (sy, cy) = yaw.sin_cos();
            let (sp, cp) = pitch.sin_cos();
            let camera = RenderCamera::from_pose(
                CameraPose {
                    position,
                    forward: [sy * cp, sp, cy * cp],
                },
                60f32.to_radians(),
                [width as u32, height as u32],
                [0.1, 2000.],
            )?;
            let profiling_frame = diagnostics.resident_cells > 0;
            if profiling_frame {
                if let Some(profile) = &mut profile {
                    profile.begin()?;
                }
            }
            let hour = 12. + start.elapsed().as_secs_f64() / 60.;
            reflection_probe.update_streamed(
                crate::reflection_probe::StreamedProbeView {
                    world: &world,
                    output: [width as u32, height as u32],
                },
                material_api,
                &program,
                &mut renderer,
                &mut textures,
            )?;
            let frame = lights.frame(camera, world.scene(), &mut program, hour)?;
            streamed_virtual.update(world.scene(), &mut virtual_textures, profile.is_some())?;
            textures.begin_frame();
            let shadow = match &mut profile {
                Some(profile) if profiling_frame => profile.measure_shadow(|| {
                    shadows.render_with_virtual(
                        ShadowSource::Scene(world.scene()),
                        camera,
                        &frame,
                        &mut textures,
                        virtual_textures.as_mut(),
                    )
                })?,
                _ => shadows.render_with_virtual(
                    ShadowSource::Scene(world.scene()),
                    camera,
                    &frame,
                    &mut textures,
                    virtual_textures.as_mut(),
                )?,
            };
            program.set_directional_shadow(shadow);
            glViewport(0, 0, width, height);
            let sky = world.scene().lighting.environment.sky;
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
                world.scene().lighting_at_hour(hour)?,
            )?;
            let view = camera.terrain_view(500., 2., 16, 65536)?;
            if let Some(virtual_textures) = &mut virtual_textures {
                let (_, _, streaming) = renderer.render_world_virtual(
                    world.scene(),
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
                    |_| true,
                )?;
                if let Some(profile) = &mut profile {
                    profile.record_virtual_textures(streaming, virtual_textures.memory());
                }
            } else {
                renderer.render_world(
                    world.scene(),
                    &mut terrain,
                    view,
                    &mut textures,
                    &program,
                    &frame,
                )?;
            }
            if let Some(profile) = &mut profile {
                profile.record_texture_memory(textures.memory());
            }
            if smoke
                && diagnostics.resident_cells > 0
                && terrain.surface_deferred_objects() == 0
                && terrain.pending_seam_objects() == 0
                && (world.scene().virtual_texture_bindings.is_empty() || virtual_textures.is_some())
                && loaded_frames == 0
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
                    return Err("World smoke scene did not render visible geometry".into());
                }
            }
            if profiling_frame {
                if let Some(profile) = &mut profile {
                    profile.end()?;
                }
            }
            let error = glGetError();
            if error != 0 {
                return Err(format!("World preview OpenGL error {error}"));
            }
            if SwapBuffers(window.dc) == 0 {
                return Err("Could not present world preview".into());
            }
            if profiling_frame {
                if let Some(profile) = &mut profile {
                    profile.presented()?;
                    if profile.complete() {
                        profile.report(Some(world.stream_metrics()), shadows.cache_counts())?;
                        break 'render;
                    }
                }
            }
            if smoke
                && diagnostics.resident_cells > 0
                && terrain.surface_deferred_objects() == 0
                && terrain.pending_seam_objects() == 0
                && (world.scene().virtual_texture_bindings.is_empty() || virtual_textures.is_some())
            {
                loaded_frames += 1;
                if loaded_frames >= 3 {
                    println!(
                        "World preview smoke passed: {} resident cells, error 0, lighting {}",
                        diagnostics.resident_cells,
                        lights.description()
                    );
                    break;
                }
            }
            if loaded_frames == 1 || now.duration_since(last_title) >= Duration::from_millis(500) {
                last_title = now;
                SetWindowTextW(
                    window.hwnd,
                    wide(&format!(
                        "Gana World Preview | {} cells | {} MiB CPU | {} MiB GPU payload | {} texture evictions | {}",
                        diagnostics.resident_cells,
                        diagnostics.estimated_bytes / (1024 * 1024),
                        shadows.gpu_memory(&renderer, None, &textures, lights.payload_bytes()).total() / (1024 * 1024),
                        textures.memory().evictions,
                        lights.description()
                    ))
                    .as_ptr(),
                );
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    };
    drop(window);
    result
}
