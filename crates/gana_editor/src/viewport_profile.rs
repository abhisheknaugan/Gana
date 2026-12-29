//! Repeatable synthetic viewport profiling for rendering comparisons.
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distribution {
    pub median_ms: f64,
    pub p95_ms: f64,
    pub samples: usize,
}

impl Distribution {
    pub fn from_durations(samples: &[Duration]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        let mut ms: Vec<_> = samples.iter().map(|d| d.as_secs_f64() * 1000.).collect();
        ms.sort_by(f64::total_cmp);
        let n = ms.len();
        Some(Self {
            median_ms: (ms[(n - 1) / 2] + ms[n / 2]) * 0.5,
            p95_ms: ms[(n * 95).div_ceil(100) - 1],
            samples: n,
        })
    }
}

#[cfg(windows)]
pub fn device_id() -> String {
    // Hex encoding keeps driver strings safe in JSON records.
    [0x1f00, 0x1f01, 0x1f02]
        .map(|key| unsafe {
            let ptr = crate::native::glGetString(key);
            if ptr.is_null() {
                return String::from("unknown");
            }
            std::ffi::CStr::from_ptr(ptr.cast())
                .to_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        })
        .join("-")
}

/// Profile real terrain edits and viewport rendering on a synthetic tiled scene.
#[cfg(windows)]
pub fn run_terrain(
    editor: &mut crate::editor::Editor,
    width: i32,
    height: i32,
    font: u32,
) -> Result<(), String> {
    use crate::{
        math::V3,
        native::{glFinish, glGetError},
        render,
    };
    use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset, Texture, Transform};
    use std::time::Instant;

    crate::sky::tone_mapping_smoke()?;
    crate::sky::runtime_parity_smoke()?;
    render::texture_update_smoke()?;
    let mut field = HeightField::flat(257, 257, 1., 0.)?;
    for (layer, color) in [[90, 112, 65, 255], [132, 108, 75, 255]]
        .into_iter()
        .enumerate()
    {
        let pixels = (0..32 * 32)
            .flat_map(|i| {
                let factor = if (i % 32 / 4 + i / 32 / 4) % 2 == 0 {
                    1.0
                } else {
                    0.8
                };
                [
                    ((color[0] as f32) * factor) as u8,
                    ((color[1] as f32) * factor) as u8,
                    ((color[2] as f32) * factor) as u8,
                    255,
                ]
            })
            .collect();
        field.set_layer_texture(layer, Some(Texture::new(32, 32, pixels)?))?;
    }
    let mut scene = Scene::default();
    let mesh = scene.add_asset(MeshAsset::new("Profile terrain".into(), field.to_mesh()?)?)?;
    scene.terrains.push(TerrainAsset { mesh, field });
    for (i, (x, z)) in [(-128., -128.), (128., -128.), (-128., 128.), (128., 128.)]
        .into_iter()
        .enumerate()
    {
        scene.objects.push(SceneObject {
            id: i as u64 + 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: format!("Terrain {i}"),
            transform: Transform {
                position: [x, 0., z],
                ..Default::default()
            },
        });
    }
    editor.scene = scene;
    let initial_scene = editor.scene.clone();
    let position = V3(-90., 85., -65.);
    let direction = (V3(-128., 0., -128.) - position).unit();
    editor.camera.position = position;
    editor.camera.yaw = direction.0.atan2(direction.2);
    editor.camera.pitch = direction.1.asin();
    for active in [false, true] {
        editor.scene = initial_scene.clone();
        // Give the edited tile its own resident surface before timing revisions.
        editor
            .scene
            .paint_terrain_tiles_with_cleanup(&[1], [-128., -128.], 6., 0.25, 1, &[])?;
        editor.selected = active.then_some(0);
        editor.terrain_brush = None;
        editor.terrain_paint = None;
        if active {
            editor.start_terrain_paint(1);
        }
        println!("Terrain profile active brush {active}");
        for _ in 0..3 {
            render::draw(editor, width, height, font);
            unsafe { glFinish() };
        }
        let warmup_deadline = Instant::now() + Duration::from_secs(10);
        while render::pending_texture_uploads() && Instant::now() < warmup_deadline {
            std::thread::sleep(Duration::from_millis(5));
            render::draw(editor, width, height, font);
            unsafe { glFinish() };
        }
        let mut edits = Vec::new();
        let mut submits = Vec::new();
        let mut frames = Vec::new();
        let initial_reuses = crate::mesh_buffer::surface_reuses();
        let initial_texture_reuses = render::texture_reuses();
        let initial_texture_transfers = render::texture_transfers();
        let initial_base_updates = render::texture_base_updates();
        let initial_local_mips = render::texture_local_mips();
        for i in 0..24 {
            let start = Instant::now();
            let result = editor.scene.paint_terrain_tiles_with_cleanup(
                &[1],
                [
                    -128. + (i % 6) as f32 * 3. - 8.,
                    -128. + (i / 6) as f32 * 3. - 5.,
                ],
                8.,
                0.45,
                1 + i % 2,
                &[],
            )?;
            if result.changed_objects.is_empty() {
                return Err("Terrain profile stroke did not change the scene".into());
            }
            edits.push(start.elapsed());
            let submit = Instant::now();
            render::draw(editor, width, height, font);
            submits.push(submit.elapsed());
            unsafe { glFinish() };
            frames.push(start.elapsed());
        }
        let error = unsafe { glGetError() };
        if error != 0 {
            return Err(format!("Terrain profile OpenGL error {error}"));
        }
        let edit = Distribution::from_durations(&edits).ok_or("No terrain edit samples")?;
        let submit = Distribution::from_durations(&submits).ok_or("No terrain submit samples")?;
        let frame = Distribution::from_durations(&frames).ok_or("No terrain frame samples")?;
        let live_base_updates = render::texture_base_updates() - initial_base_updates;
        let local_mip_updates = render::texture_local_mips() - initial_local_mips;
        // Allow asynchronous mip preparation to complete after the stroke ends.
        let deadline = Instant::now() + Duration::from_secs(10);
        while crate::render::pending_texture_uploads() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            render::draw(editor, width, height, font);
            unsafe { glFinish() };
        }
        let surface_reuses = crate::mesh_buffer::surface_reuses() - initial_reuses;
        let texture_reuses = render::texture_reuses() - initial_texture_reuses;
        let texture_transfers = render::texture_transfers() - initial_texture_transfers;
        println!("Terrain profile reused {surface_reuses} indexed surface buffers");
        println!("Terrain profile transferred {texture_transfers} texture allocations and updated {texture_reuses}");
        println!("Terrain profile published {live_base_updates} base updates during strokes");
        println!(
            "Terrain profile completed {local_mip_updates} localized mip updates during strokes"
        );
        println!("Terrain profile: edit p50 {:.3} p95 {:.3} ms, submit p50 {:.3} p95 {:.3} ms, synchronized frame p50 {:.3} p95 {:.3} ms, {} samples", edit.median_ms, edit.p95_ms, submit.median_ms, submit.p95_ms, frame.median_ms, frame.p95_ms, frame.samples);
        println!(
            r#"GANA_TERRAIN_PROFILE {{"version":1,"scene":"four_textured_tiles_257","active_brush":{active},"surface_reuses":{surface_reuses},"texture_transfers":{texture_transfers},"texture_updates":{texture_reuses},"live_base_updates":{live_base_updates},"local_mip_updates":{local_mip_updates},"width":{width},"height":{height},"device":"{}","edit_p50_ms":{:.6},"edit_p95_ms":{:.6},"submit_p50_ms":{:.6},"submit_p95_ms":{:.6},"frame_p50_ms":{:.6},"frame_p95_ms":{:.6},"samples":{}}}"#,
            device_id(),
            edit.median_ms,
            edit.p95_ms,
            submit.median_ms,
            submit.p95_ms,
            frame.median_ms,
            frame.p95_ms,
            frame.samples
        );
    }
    Ok(())
}

#[cfg(windows)]
pub fn run(
    editor: &mut crate::editor::Editor,
    width: i32,
    height: i32,
    font: u32,
) -> Result<(), String> {
    use crate::{gpu_timing, math::V3, native::glFinish, render};
    use gana_core::{Material, PointLight, Scene, SceneObject, Transform};
    use std::time::Instant;

    let device = device_id();
    let sphere =
        gana_assets::import_gltf(std::path::Path::new("examples/assets/smooth-sphere.gltf"))
            .map_err(|e| format!("Cannot load benchmark sphere: {e}"))?;
    let mut scene = Scene::default();
    let sphere_id = scene.add_asset(sphere)?;
    scene.lighting.shadows = true;
    for i in 0..24 * 24 {
        let palette = (i % 4) as usize;
        let color = [
            [0.65, 0.25, 0.08, 1.],
            [0.15, 0.40, 0.65, 1.],
            [0.35, 0.55, 0.20, 1.],
            [0.55, 0.50, 0.40, 1.],
        ][palette];
        scene.objects.push(SceneObject {
            id: i + 1,
            parent: None,
            mesh: (palette == 0).then_some(sphere_id),
            material: Some(Material {
                base_color: color,
                roughness: 0.2 + palette as f32 * 0.2,
                metallic: if palette == 0 { 0.65 } else { 0. },
                ..Material::default()
            }),
            name: "Profile object".into(),
            transform: Transform {
                position: [(i % 24) as f32 * 2. - 23., 0., (i / 24) as f32 * 2. - 23.],
                ..Transform::default()
            },
        });
    }
    for position in [
        [-12., 4., -12.],
        [12., 4., -12.],
        [-12., 4., 12.],
        [12., 4., 12.],
    ] {
        scene.point_lights.push(PointLight {
            position,
            color: [1., 0.75, 0.5],
            intensity: 25.,
            radius: 12.,
        });
    }
    editor.scene = scene;
    editor.selected = None;
    editor.viewport_diagnostics = true;
    let views = [
        ("overview", V3(32., 28., 36.), true),
        ("detail", V3(7., 6., 9.), true),
        ("overview_no_shadows", V3(32., 28., 36.), false),
    ];
    let mut cpu: [Vec<Duration>; 3] = std::array::from_fn(|_| Vec::new());
    let mut frames: [Vec<Duration>; 3] = std::array::from_fn(|_| Vec::new());
    let mut gpu_world: [Vec<Duration>; 3] = std::array::from_fn(|_| Vec::new());
    let mut gpu_post: [Vec<Duration>; 3] = std::array::from_fn(|_| Vec::new());
    for round in 0..2 {
        for step in 0..3 {
            let index = if round == 0 { step } else { 2 - step };
            let (_, position, shadows) = views[index];
            let direction = (V3::default() - position).unit();
            editor.camera.position = position;
            editor.camera.yaw = direction.0.atan2(direction.2);
            editor.camera.pitch = direction.1.asin();
            editor.scene.lighting.shadows = shadows;
            for _ in 0..3 {
                render::draw(editor, width, height, font);
                unsafe { glFinish() };
            }
            for _ in 0..12 {
                let start = Instant::now();
                render::draw(editor, width, height, font);
                let submit = start.elapsed();
                unsafe { glFinish() };
                frames[index].push(start.elapsed());
                cpu[index].push(submit);
                // The resolved timestamp belongs to an earlier warmed frame.
                if let gpu_timing::Status::Ready(sample) = gpu_timing::status() {
                    if sample.world_ms.is_finite()
                        && sample.post_ms.is_finite()
                        && sample.world_ms >= 0.
                        && sample.post_ms >= 0.
                    {
                        gpu_world[index].push(Duration::from_secs_f64(sample.world_ms / 1000.));
                        gpu_post[index].push(Duration::from_secs_f64(sample.post_ms / 1000.));
                    }
                }
            }
        }
    }
    for (i, (name, _, _)) in views.iter().enumerate() {
        let c = Distribution::from_durations(&cpu[i]).ok_or("No CPU samples")?;
        let f = Distribution::from_durations(&frames[i]).ok_or("No frame samples")?;
        println!("Viewport profile {name} -- CPU submit p50 {:.3} p95 {:.3} ms, synchronized frame p50 {:.3} p95 {:.3} ms, {} samples",
            c.median_ms, c.p95_ms, f.median_ms, f.p95_ms, f.samples);
        let world = Distribution::from_durations(&gpu_world[i]);
        let post = Distribution::from_durations(&gpu_post[i]);
        // Fixed scenario names contain only ASCII letters and underscores.
        let gpu_json = match (world, post) {
            (Some(world), Some(post)) => format!(
                r#"{{"world_p50_ms":{:.6},"world_p95_ms":{:.6},"post_p50_ms":{:.6},"post_p95_ms":{:.6},"samples":{}}}"#,
                world.median_ms, world.p95_ms, post.median_ms, post.p95_ms, world.samples
            ),
            _ => "null".into(),
        };
        println!(
            r#"GANA_PROFILE {{"version":1,"scene":"mixed_grid_v1","view":"{name}","width":{width},"height":{height},"device":"{device}","cpu_p50_ms":{:.6},"cpu_p95_ms":{:.6},"frame_p50_ms":{:.6},"frame_p95_ms":{:.6},"samples":{},"gpu":{gpu_json}}}"#,
            c.median_ms, c.p95_ms, f.median_ms, f.p95_ms, f.samples
        );
        match (world, post) {
            (Some(world), Some(post)) => println!(
                "Viewport profile {name} -- GPU world p50 {:.3} p95 {:.3} ms, post p50 {:.3} p95 {:.3} ms, {} samples",
                world.median_ms, world.p95_ms, post.median_ms, post.p95_ms, world.samples
            ),
            _ => println!("Viewport profile {name} -- GPU timing unavailable"),
        }
    }
    editor.viewport_diagnostics = false;
    render::draw(editor, width, height, font);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributions_handle_empty_even_and_tail_samples() {
        assert_eq!(Distribution::from_durations(&[]), None);
        let samples: Vec<_> = (1..=20).rev().map(Duration::from_millis).collect();
        let result = Distribution::from_durations(&samples).unwrap();
        assert!((result.median_ms - 10.5).abs() < 0.0001);
        assert!((result.p95_ms - 19.).abs() < 0.0001);
        assert_eq!(result.samples, 20);
    }
}
