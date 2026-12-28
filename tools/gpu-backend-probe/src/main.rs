//! Offscreen backend qualification using Gana mesh data.
use gana_core::{Material, Mesh};
use std::{error::Error, sync::mpsc, time::Instant};
use wgpu::util::DeviceExt;

const SIZE: u32 = 64;
const SHADER: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
}
@vertex fn vs(@location(0) position: vec3<f32>, @location(1) color: vec3<f32>) -> VertexOutput {
    var out: VertexOutput;
    out.position = vec4<f32>(position.xy, position.z * 0.5 + 0.5, 1.0);
    out.color = color;
    return out;
}
@fragment fn fs(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#;

fn scene_mesh() -> Result<Mesh, String> {
    Mesh::new(
        vec![
            [-0.9, -0.8, 0.],
            [-0.1, -0.8, 0.],
            [-0.5, 0.8, 0.],
            [0.1, -0.8, 0.],
            [0.9, -0.8, 0.],
            [0.5, 0.8, 0.],
            [-0.9, -0.8, 0.5],
            [-0.1, -0.8, 0.5],
            [-0.5, 0.8, 0.5],
        ],
        vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]],
    )?
    .with_materials(
        vec![
            Material {
                base_color: [0.8, 0.1, 0.05, 1.],
                ..Default::default()
            },
            Material {
                base_color: [0.05, 0.7, 0.1, 1.],
                ..Default::default()
            },
            Material {
                base_color: [0.05, 0.1, 0.9, 1.],
                ..Default::default()
            },
        ],
        vec![0, 1, 2],
    )
}

fn vertices(mesh: &Mesh) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (triangle, &slot) in mesh.triangles().iter().zip(mesh.triangle_materials()) {
        let color = mesh.materials()[slot as usize].base_color;
        for &index in triangle {
            for value in mesh.vertices()[index as usize].iter().chain(&color[..3]) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    bytes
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
    let mesh = scene_mesh()?;
    let vertex_bytes = vertices(&mesh);
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Gana mesh vertices"),
        contents: &vertex_bytes,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Gana probe shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Gana probe pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 24,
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
    let mut encoder = device.create_command_encoder(&Default::default());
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
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..(vertex_bytes.len() / 24) as u32, 0..1);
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
    println!(
        "Pixels left {left:?}, right {right:?}, background {background:?}; elapsed {:?}",
        start.elapsed()
    );
    if left[0] < 190 || right[1] < 165 || background != [0, 0, 0, 255] {
        return Err("GPU readback differs from expected Gana material colors".into());
    }
    drop(data);
    readback.unmap();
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

    #[test]
    fn mesh_upload_contains_each_triangle_material() {
        let mesh = scene_mesh().unwrap();
        let bytes = vertices(&mesh);
        assert_eq!(bytes.len(), mesh.triangles().len() * 3 * 24);
        let first_color = f32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let back_color =
            f32::from_le_bytes(bytes[2 * 3 * 24 + 12..2 * 3 * 24 + 16].try_into().unwrap());
        assert_eq!(first_color, mesh.materials()[0].base_color[0]);
        assert_eq!(back_color, mesh.materials()[2].base_color[0]);
    }
}
