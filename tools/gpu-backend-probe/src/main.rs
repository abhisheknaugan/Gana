//! Offscreen backend qualification using Gana mesh data.
use gana_core::{Material, Mesh, SceneLighting, Texture};
use gana_runtime::{CameraPose, DirectionalShadow, MaterialFrame, RenderCamera};
use std::{error::Error, sync::mpsc, time::Instant};
use wgpu::util::DeviceExt;

#[cfg(windows)]
mod opengl;

const SIZE: u32 = 64;
const SHADER: &str = include_str!("material.wgsl");
const VERTEX_STRIDE: u64 = 56;

fn scene_mesh() -> Result<Mesh, String> {
    let mesh = Mesh::new(
        vec![
            [-0.9, -0.8, 0.],
            [-0.1, -0.8, 0.],
            [-0.5, 0.8, 0.],
            [0.1, -0.8, 0.],
            [0.9, -0.8, 0.],
            [0.5, 0.8, 0.],
            [-0.9, -0.8, -0.5],
            [-0.1, -0.8, -0.5],
            [-0.5, 0.8, -0.5],
        ],
        vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]],
    )?
    .with_materials(
        vec![
            Material {
                base_color: [0.8, 0.1, 0.05, 1.],
                roughness: 0.25,
                metallic: 0.1,
                ..Default::default()
            },
            Material {
                base_color: [0.05, 0.7, 0.1, 1.],
                roughness: 0.65,
                metallic: 0.8,
                ..Default::default()
            },
            Material {
                base_color: [0.05, 0.1, 0.9, 1.],
                ..Default::default()
            },
        ],
        vec![0, 1, 2],
    )?;
    with_probe_texture(mesh)
}

fn with_probe_texture(mesh: Mesh) -> Result<Mesh, String> {
    let uv = mesh
        .vertices()
        .iter()
        .map(|p| [(p[0] + 1.) * 0.5, (p[1] + 1.) * 0.5])
        .collect();
    let mut pixels = Vec::new();
    for y in 0..4u8 {
        for x in 0..4u8 {
            pixels.extend_from_slice(&[64 + x * 48, 64 + y * 48, 224 - (x + y) * 20, 255]);
        }
    }
    let slots = mesh.materials().len();
    mesh.with_textures(uv, vec![Texture::new(4, 4, pixels)?], vec![Some(0); slots])
}

fn shadow_mesh() -> Result<Mesh, String> {
    let mesh = Mesh::new(
        vec![
            [-0.9, -0.9, 0.],
            [0.9, -0.9, 0.],
            [0.9, 0.9, 0.],
            [-0.9, 0.9, 0.],
            [-0.2, -0.2, 0.5],
            [0.2, -0.2, 0.5],
            [0.2, 0.2, 0.5],
            [-0.2, 0.2, 0.5],
        ],
        vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
    )?
    .with_materials(
        vec![
            Material {
                base_color: [0.7, 0.7, 0.7, 1.],
                roughness: 0.7,
                ..Default::default()
            },
            Material {
                base_color: [0.7, 0.2, 0.1, 1.],
                roughness: 0.4,
                ..Default::default()
            },
        ],
        vec![0, 0, 1, 1],
    )?;
    with_probe_texture(mesh)
}

fn vertices(mesh: &Mesh) -> Vec<u8> {
    let mut bytes = Vec::new();
    let normals = mesh.smooth_normals();
    for (triangle, &slot) in mesh.triangles().iter().zip(mesh.triangle_materials()) {
        let material = mesh.materials()[slot as usize];
        for &index in triangle {
            let index = index as usize;
            for value in mesh.vertices()[index]
                .iter()
                .chain(&normals[index])
                .chain(&material.base_color)
                .chain(&[material.roughness, material.metallic])
                .chain(&mesh.texcoords()[index])
            {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    bytes
}

// Match the sRGB decode, repeat addressing and bilinear filtering of the
// production color texture path for the magnified probe texture.
fn sample_color(texture: &Texture, uv: [f32; 2]) -> [f32; 3] {
    let (w, h) = (texture.width() as i32, texture.height() as i32);
    let p = [uv[0] * w as f32 - 0.5, uv[1] * h as f32 - 0.5];
    let lo = [p[0].floor() as i32, p[1].floor() as i32];
    let f = [p[0] - p[0].floor(), p[1] - p[1].floor()];
    let texel = |x: i32, y: i32, channel: usize| {
        let offset = ((y.rem_euclid(h) * w + x.rem_euclid(w)) * 4) as usize;
        let c = f32::from(texture.pixels()[offset + channel]) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    std::array::from_fn(|i| {
        let a = texel(lo[0], lo[1], i) * (1. - f[0]) + texel(lo[0] + 1, lo[1], i) * f[0];
        let b = texel(lo[0], lo[1] + 1, i) * (1. - f[0]) + texel(lo[0] + 1, lo[1] + 1, i) * f[0];
        a * (1. - f[1]) + b * f[1]
    })
}

fn frame_bytes(frame: &MaterialFrame, shadow: Option<DirectionalShadow>) -> Vec<u8> {
    let mut values = frame.view_projection.to_vec();
    for vector in [
        frame.eye,
        frame.light_direction,
        frame.light_color,
        frame.ambient_color,
        frame.sky_color,
        frame.ground_color,
        [
            frame.environment_reflection,
            if shadow.is_some() { 1. } else { 0. },
            0.,
        ],
    ] {
        values.extend_from_slice(&vector);
        values.push(0.);
    }
    values.extend_from_slice(&shadow.map_or([0.; 16], |s| s.clip));
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

#[cfg(windows)]
fn compare_images(actual: &[u8], expected: &[u8]) -> (usize, f64, u8) {
    assert_eq!(actual.len(), expected.len());
    let mut different = 0;
    let mut total = 0u64;
    let mut maximum = 0;
    for (a, b) in actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0.iter())
    {
        let mut pixel_diff = 0;
        for (&a, &b) in a.iter().zip(b) {
            let diff = a.abs_diff(b);
            total += u64::from(diff);
            maximum = maximum.max(diff);
            pixel_diff = pixel_diff.max(diff);
        }
        different += usize::from(pixel_diff > 3);
    }
    (different, total as f64 / actual.len() as f64, maximum)
}

// CPU reference for the texture-free, directional and environment terms in
// instanced_material.frag. This intentionally excludes fog and local lights.
fn reference(frame: &MaterialFrame, position: [f32; 3], material: Material) -> [u8; 4] {
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
    let normalize = |a: [f32; 3]| {
        let len = dot(a, a).sqrt();
        a.map(|v| v / len)
    };
    let n = [0., 0., 1.];
    let v = normalize(std::array::from_fn(|i| frame.eye[i] - position[i]));
    let l = normalize(frame.light_direction);
    let h = normalize(std::array::from_fn(|i| v[i] + l[i]));
    let nl = dot(n, l).max(0.);
    let nv = dot(n, v).max(0.0001);
    let nh = dot(n, h).max(0.);
    let vh = dot(v, h).max(0.);
    let r = material.roughness.clamp(0.045, 1.);
    let m = material.metallic;
    let a2 = r.powi(4);
    let d = nh * nh * (a2 - 1.) + 1.;
    let distribution = a2 / (std::f32::consts::PI * d * d).max(0.000001);
    let k = (r + 1.).powi(2) / 8.;
    let geometry = (nv / (nv * (1. - k) + k)) * (nl / (nl * (1. - k) + k));
    let reflected_y = -v[1];
    let mut rgba = [0u8; 4];
    for (i, channel) in rgba[..3].iter_mut().enumerate() {
        let base = material.base_color[i];
        let f0 = 0.04 * (1. - m) + base * m;
        let fresnel = f0 + (1. - f0) * (1. - vh).powi(5);
        let specular = distribution * geometry * fresnel / (4. * nv * nl).max(0.0001);
        let diffuse = (1. - fresnel) * (1. - m) * base / std::f32::consts::PI;
        let direct = (diffuse + specular) * frame.light_color[i] * nl;
        let view_fresnel = f0 + (1. - f0) * (1. - nv).powi(5);
        let hemi = (frame.ground_color[i] + frame.sky_color[i]) * 0.5;
        let t = (reflected_y * 0.5 + 0.5).clamp(0., 1.);
        let env = (frame.ground_color[i] * (1. - t) + frame.sky_color[i] * t) * (1. - r * r)
            + hemi * r * r;
        let indirect = frame.ambient_color[i]
            * (hemi * base * (1. - m) + env * view_fresnel * frame.environment_reflection);
        *channel = ((direct + indirect) * 255.).round().clamp(0., 255.) as u8;
    }
    rgba[3] = (material.base_color[3] * 255.).round() as u8;
    rgba
}

async fn probe(backend: wgpu::Backends) -> Result<(), Box<dyn Error>> {
    let start = Instant::now();
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend;
    let instance = wgpu::Instance::new(desc);
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await?;
    let info = adapter.get_info();
    println!(
        "Adapter {:?} | {} | driver {} {}",
        info.backend, info.name, info.driver, info.driver_info
    );
    println!(
        "Features {:?} | max texture dimension {}",
        adapter.features(),
        adapter.limits().max_texture_dimension_2d
    );
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await?;
    let camera = RenderCamera::from_pose(
        CameraPose {
            position: [0., 0., 3.],
            forward: [0., 0., -1.],
        },
        0.6,
        [SIZE, SIZE],
        [0.1, 100.],
    )?;
    let daylight = SceneLighting {
        direction: [0.4, 0.7, 1.],
        intensity: 0.8,
        ambient: 0.3,
        ..Default::default()
    };
    let sunset = SceneLighting {
        direction: [-0.8, 0.3, 0.6],
        intensity: 0.55,
        ambient: 0.25,
        environment: gana_core::EnvironmentLighting::sunset(),
        ..daylight
    };
    let initial_frame = camera.material_frame(daylight)?;
    let frame_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Gana camera and lighting"),
        contents: &frame_bytes(&initial_frame, None),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });
    let mesh = scene_mesh()?;
    let shadow_mesh = shadow_mesh()?;
    #[cfg(windows)]
    let mut gl_reference = opengl::Renderer::new()?;
    let vertex_bytes = vertices(&mesh);
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Gana mesh vertices"),
        contents: &vertex_bytes,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let shadow_vertices = vertices(&shadow_mesh);
    let shadow_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Gana shadow scene vertices"),
        contents: &shadow_vertices,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Gana probe shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x2, 4 => Float32x2];
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Gana probe pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let source = &mesh.textures()[0];
    let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Gana directional shadow pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_shadow"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });
    let shadow_bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Gana shadow frame bindings"),
        layout: &shadow_pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: frame_buffer.as_entire_binding(),
        }],
    });
    let shadow_map = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Gana directional shadow map"),
        size: wgpu::Extent3d {
            width: 512,
            height: 512,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let shadow_view = shadow_map.create_view(&Default::default());
    let base_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Gana sRGB base color"),
        size: wgpu::Extent3d {
            width: source.width(),
            height: source.height(),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        base_texture.as_image_copy(),
        source.pixels(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(source.width() * 4),
            rows_per_image: Some(source.height()),
        },
        base_texture.size(),
    );
    let base_view = base_texture.create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let frame_bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Gana frame bindings"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&base_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&shadow_view),
            },
        ],
    });
    let extent = wgpu::Extent3d {
        width: SIZE,
        height: SIZE,
        depth_or_array_layers: 1,
    };
    let image = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Gana probe color"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = image.create_view(&Default::default());
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Gana probe depth"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let depth_view = depth.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Gana probe readback"),
        size: u64::from(SIZE * SIZE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let moved_camera = RenderCamera::from_pose(
        CameraPose {
            position: [0.08, 0.03, 3.],
            forward: [-0.02, -0.01, -1.],
        },
        0.6,
        [SIZE, SIZE],
        [0.1, 100.],
    )?;
    let mut shadow_control = None;
    for (name, camera, lighting, scene, vertices, scene_buffer, shadows) in [
        (
            "daylight",
            camera,
            daylight,
            &mesh,
            &vertex_bytes,
            &buffer,
            false,
        ),
        (
            "sunset",
            moved_camera,
            sunset,
            &mesh,
            &vertex_bytes,
            &buffer,
            false,
        ),
        (
            "shadow control",
            camera,
            daylight,
            &shadow_mesh,
            &shadow_vertices,
            &shadow_buffer,
            false,
        ),
        (
            "directional shadow",
            camera,
            daylight,
            &shadow_mesh,
            &shadow_vertices,
            &shadow_buffer,
            true,
        ),
    ] {
        let frame = camera.material_frame(lighting)?;
        let shadow = if shadows {
            Some(DirectionalShadow::camera_local(
                [0.; 3],
                lighting.direction,
                2.,
                4.,
                512,
            )?)
        } else {
            None
        };
        queue.write_buffer(&frame_buffer, 0, &frame_bytes(&frame, shadow));
        let mut encoder = device.create_command_encoder(&Default::default());
        if shadows {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Gana shadow depth pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&shadow_pipeline);
            pass.set_bind_group(0, &shadow_bindings, &[]);
            pass.set_vertex_buffer(0, scene_buffer.slice(..));
            pass.draw(0..(vertices.len() as u64 / VERTEX_STRIDE) as u32, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Gana probe pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &frame_bindings, &[]);
            pass.set_vertex_buffer(0, scene_buffer.slice(..));
            pass.draw(0..(vertices.len() as u64 / VERTEX_STRIDE) as u32, 0..1);
        }
        encoder.copy_texture_to_buffer(
            image.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(SIZE * 4),
                    rows_per_image: Some(SIZE),
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        let (send, receive) = mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
        device.poll(wgpu::PollType::wait_indefinitely())?;
        receive.recv()??;
        let data = readback.slice(..).get_mapped_range()?;
        let pixel = |x: u32, y: u32| -> [u8; 4] {
            let offset = ((y * SIZE + x) * 4) as usize;
            data[offset..offset + 4].try_into().unwrap()
        };
        let (left, right, background) = (pixel(16, 32), pixel(48, 32), pixel(32, 4));
        #[cfg(windows)]
        let gl_image = gl_reference.render(scene, &frame, SIZE, shadow)?;
        #[cfg(windows)]
        {
            let (different, mean, maximum) = compare_images(&data, &gl_image);
            println!("{name} OpenGL comparison: {different}/{} pixels over 3, mean channel error {mean:.3}, max {maximum}", SIZE * SIZE);
            if different > (SIZE * SIZE / 100) as usize {
                return Err(
                    format!("{name} image differs from OpenGL beyond the 1% tolerance").into(),
                );
            }
        }
        if name == "shadow control" {
            shadow_control = Some(data.to_vec());
        }
        if shadows {
            let control = shadow_control.as_ref().ok_or("Missing shadow control")?;
            let changed = data
                .as_chunks::<4>()
                .0
                .iter()
                .zip(control.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(b.iter()).any(|(&x, &y)| x.abs_diff(y) > 3))
                .count();
            println!("Directional shadow changed {changed} pixels");
            // The receiver should remain lit away from the small caster. A
            // widespread change catches self-shadowing on the angled plane.
            if !(20..=500).contains(&changed) {
                return Err(
                    "Directional shadow is missing or affects too much of the receiver".into(),
                );
            }
        }
        if name == "daylight" || name == "sunset" {
            for (x, actual, material) in [
                (16, left, mesh.materials()[0]),
                (48, right, mesh.materials()[1]),
            ] {
                let ndc = [
                    2. * (x as f32 + 0.5) / SIZE as f32 - 1.,
                    1. - 2. * 32.5 / SIZE as f32,
                ];
                let ray = camera.ray_at_ndc(ndc).ok_or("Invalid camera ray")?;
                let distance = -frame.eye[2] / ray[2];
                let position = std::array::from_fn(|i| frame.eye[i] + ray[i] * distance);
                let uv = [(position[0] + 1.) * 0.5, (position[1] + 1.) * 0.5];
                let sampled = sample_color(source, uv);
                let mut material = material;
                for (base, sample) in material.base_color[..3].iter_mut().zip(sampled) {
                    *base *= sample;
                }
                let expected = reference(&frame, position, material);
                println!("{name} pixel {x},32 actual {actual:?}, reference {expected:?}");
                if actual.iter().zip(expected).any(|(&a, b)| a.abs_diff(b) > 3) {
                    return Err("GPU material differs from the CPU reference".into());
                }
            }
            if background != [0, 0, 0, 255] {
                return Err("GPU background differs from the clear color".into());
            }
        }
        drop(data);
        readback.unmap();
    }
    println!(
        "Probe initialization and readback elapsed {:?}",
        start.elapsed()
    );
    Ok(())
}

fn main() {
    let backend = match std::env::args().nth(1).as_deref().unwrap_or("vulkan") {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        _ => {
            eprintln!("Usage: gana-gpu-backend-probe [vulkan|dx12]");
            std::process::exit(2);
        }
    };
    if let Err(error) = pollster::block_on(probe(backend)) {
        eprintln!("Backend probe failed: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn image_comparison_counts_pixels_above_tolerance() {
        let (count, mean, max) =
            compare_images(&[0, 3, 0, 255, 0, 0, 9, 255], &[0, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(count, 1);
        assert_eq!(max, 9);
        assert_eq!(mean, 1.5);
    }

    #[test]
    fn mesh_upload_contains_each_triangle_material() {
        let mesh = scene_mesh().unwrap();
        let bytes = vertices(&mesh);
        assert_eq!(
            bytes.len(),
            mesh.triangles().len() * 3 * VERTEX_STRIDE as usize
        );
        let first_color = f32::from_le_bytes(bytes[24..28].try_into().unwrap());
        let back_color = f32::from_le_bytes(
            bytes[2 * 3 * VERTEX_STRIDE as usize + 24..2 * 3 * VERTEX_STRIDE as usize + 28]
                .try_into()
                .unwrap(),
        );
        assert_eq!(first_color, mesh.materials()[0].base_color[0]);
        assert_eq!(back_color, mesh.materials()[2].base_color[0]);
    }
}
