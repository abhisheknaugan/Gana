//! GPU pixel check for the editor-independent runtime tone mapper.
use crate::gl_api::{apis, draw_apis, load};
use crate::native::{glFinish, glGetError, glReadPixels};
use std::ffi::c_void;

macro_rules! gl {
    ($name:literal, $ty:ty) => {
        unsafe { load::<$ty>(concat!($name, "\0").as_bytes())? }
    };
}
use gana_core::{
    Material, Mesh, MeshAsset, Scene, SceneObject, SurfaceTextures, Texture, Transform,
};
use gana_runtime::{
    GlHdrTarget, GlMaterialApi, GlMaterialProgram, GlMipTextureDevice, GlSceneRenderer,
    GlSceneState, GlSceneStateApi, GlSceneView, GlStreamedSurfaceBindings, GlSurfaceMipStream,
    GlTextureDevice, GlToneMapper, MaterialFrame, RenderBatcher, SurfaceMipStream,
    TextureProjection, ToneMapper, ViewFrustum,
};

/// Check linear HDR response against analytic GGX at several light angles.
/// Narrow metallic lobes must retain their peak at normal incidence.
unsafe fn material_response_smoke(
    target: &mut GlHdrTarget,
    material_api: GlMaterialApi,
) -> Result<(), String> {
    target.resize(8, 8)?;
    let (buffers, draws, textures) = unsafe { draw_apis()? };
    let program = unsafe { GlMaterialProgram::new(material_api)? };
    let mut renderer = unsafe { GlSceneRenderer::new(buffers, draws, 1024 * 1024, 1024 * 1024)? };
    let mut textures = unsafe { GlTextureDevice::new(textures, 1024 * 1024) };
    let mesh = Mesh::new(
        vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
        vec![[0, 1, 2], [0, 2, 3]],
    )?;
    let mut scene = Scene::default();
    let id = scene.add_asset(MeshAsset::new("material calibration".into(), mesh)?)?;
    scene.objects.push(SceneObject {
        id: 1,
        mesh: Some(id),
        parent: None,
        material: None,
        name: "material calibration".into(),
        transform: Transform::default(),
    });
    // Pixel (4, 4) in the 8 by 8 identity projection is at (0.125, 0.125).
    let frame = MaterialFrame {
        view_projection: [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ],
        eye: [0.125, 0.125, 2.],
        light_direction: [0., 0., 1.],
        light_color: [1.; 3],
        ambient_color: [0.; 3],
        sky_color: [0.; 3],
        ground_color: [0.; 3],
        environment_reflection: 0.,
        cloud_coverage: 0.,
        fog: Default::default(),
        surface_wetness: 0.,
        local_lights: Default::default(),
    };
    let clear: unsafe extern "system" fn(u32, i32, *const f32) =
        unsafe { load(b"glClearBufferfv\0")? };
    for cosine in [1.0_f32, 0.95, 0.7, 0.2] {
        let frame = MaterialFrame {
            light_direction: [(1. - cosine * cosine).sqrt(), 0., cosine],
            ..frame
        };
        for metallic in [0., 1.] {
            for roughness in [0.1_f32, 0.25, 0.5, 1.] {
                scene.objects[0].material = Some(Material {
                    base_color: [0.8, 0.4, 0.2, 1.],
                    roughness,
                    metallic,
                    ..Default::default()
                });
                target.begin()?;
                unsafe {
                    for state in [0x0b71, 0x0b44, 0x0be2, 0x0c11, 0x0b90] {
                        crate::native::glDisable(state);
                    }
                    crate::native::glColorMask(1, 1, 1, 1);
                    clear(0x1800, 0, [0.0_f32; 4].as_ptr());
                }
                renderer.render_culled(
                    &scene,
                    &mut textures,
                    &program,
                    GlSceneView {
                        max_instances: 16,
                        material_frame: frame,
                    },
                )?;
                let mut pixel = [0.0_f32; 4];
                unsafe { glReadPixels(4, 4, 1, 1, 0x1908, 0x1406, pixel.as_mut_ptr().cast()) };
                let base = [0.8_f32, 0.4, 0.2];
                for channel in 0..3 {
                    let f0 = 0.04 * (1. - metallic) + base[channel] * metallic;
                    let vh = ((1. + cosine) * 0.5).sqrt();
                    let fresnel = f0 + (1. - f0) * (1. - vh).powi(5);
                    let alpha2 = roughness.powi(4);
                    let d = 1. - vh * vh + vh * vh * alpha2;
                    let distribution = alpha2 / (std::f32::consts::PI * d * d);
                    let visibility =
                        0.5 / (cosine + (cosine * cosine * (1. - alpha2) + alpha2).sqrt());
                    let expected = ((1. - fresnel) * (1. - metallic) * base[channel]
                        / std::f32::consts::PI
                        + distribution * visibility * fresnel)
                        * cosine;
                    if !pixel[channel].is_finite()
                        || (pixel[channel] - expected).abs() > 0.003 + 0.015 * expected
                    {
                        return Err(format!("GGX response mismatch at light cosine {cosine}, metallic {metallic}, roughness {roughness}, channel {channel}: {} versus {expected}", pixel[channel]));
                    }
                }
            }
        }
    }
    // A varying vertex normal should broaden a subpixel specular highlight.
    let z = 0.75_f32.sqrt();
    let length = (0.0625_f32.powi(2) + z * z).sqrt();
    let normal = [0.0625 / length, 0., z / length];
    let frame = MaterialFrame {
        eye: [0.125 + 2. * normal[0], 0.125, 2. * normal[2]],
        light_direction: normal,
        ..frame
    };
    let mut highlights = [0.0_f32; 2];
    for (index, normals) in [
        vec![normal; 4],
        vec![[-0.5, 0., z], [0.5, 0., z], [0.5, 0., z], [-0.5, 0., z]],
    ]
    .into_iter()
    .enumerate()
    {
        let mesh = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            vec![[0, 1, 2], [0, 2, 3]],
        )?
        .with_vertex_normals(normals)?;
        let id = scene.add_asset(MeshAsset::new(format!("normal filter {index}"), mesh)?)?;
        scene.objects[0].mesh = Some(id);
        scene.objects[0].material = Some(Material {
            base_color: [0.8, 0.4, 0.2, 1.],
            roughness: 0.1,
            metallic: 1.,
            ..Default::default()
        });
        target.begin()?;
        unsafe { clear(0x1800, 0, [0.0_f32; 4].as_ptr()) };
        renderer.render_culled(
            &scene,
            &mut textures,
            &program,
            GlSceneView {
                max_instances: 16,
                material_frame: frame,
            },
        )?;
        let mut pixel = [0.0_f32; 4];
        unsafe { glReadPixels(4, 4, 1, 1, 0x1908, 0x1406, pixel.as_mut_ptr().cast()) };
        highlights[index] = pixel[0];
    }
    if !highlights.iter().all(|x| x.is_finite())
        || highlights[0] < 1.
        || highlights[1] <= 0.
        || highlights[1] >= highlights[0] * 0.25
    {
        return Err(format!(
            "Normal variation did not broaden the highlight: {highlights:?}"
        ));
    }
    println!("Runtime normal-filter highlight samples {highlights:?}");
    // Minified normal maps must retain variation through the mip chain.
    let frame = MaterialFrame {
        eye: [0.125, 0.125, 2.],
        light_direction: [0., 0., 1.],
        ..frame
    };
    let mut mip_highlights = [0.0_f32; 2];
    for (index, varied) in [false, true].into_iter().enumerate() {
        let pixels: Vec<u8> = (0..64 * 64)
            .flat_map(|i| {
                if !varied {
                    [128, 128, 255, 255]
                } else if i % 2 == 0 {
                    [191, 128, 238, 255]
                } else {
                    [64, 127, 238, 255]
                }
            })
            .collect();
        let mesh = Mesh::new(
            vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            vec![[0, 1, 2], [0, 2, 3]],
        )?
        .with_materials(
            vec![Material {
                base_color: [0.8, 0.4, 0.2, 1.],
                roughness: 0.1,
                metallic: 1.,
                ..Default::default()
            }],
            vec![0, 0],
        )?
        .with_textures(
            vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
            vec![Texture::new(64, 64, pixels)?],
            vec![None],
        )?
        .with_normal_textures(vec![Some(gana_core::NormalTexture {
            texture: 0,
            scale: 1.,
        })])?;
        let id = scene.add_asset(MeshAsset::new(format!("normal mip {index}"), mesh)?)?;
        scene.objects[0].mesh = Some(id);
        scene.objects[0].material = None;
        target.begin()?;
        unsafe { clear(0x1800, 0, [0.0_f32; 4].as_ptr()) };
        renderer.render_culled(
            &scene,
            &mut textures,
            &program,
            GlSceneView {
                max_instances: 16,
                material_frame: frame,
            },
        )?;
        let mut pixel = [0.0_f32; 4];
        unsafe { glReadPixels(4, 4, 1, 1, 0x1908, 0x1406, pixel.as_mut_ptr().cast()) };
        mip_highlights[index] = pixel[0];
    }
    if !mip_highlights.iter().all(|x| x.is_finite())
        || mip_highlights[0] < 1.
        || mip_highlights[1] <= 0.
        || mip_highlights[1] >= mip_highlights[0] * 0.25
    {
        return Err(format!(
            "Normal mip variance did not broaden the highlight: {mip_highlights:?}"
        ));
    }
    println!("Runtime normal mip highlight samples {mip_highlights:?}");
    target.end([8, 8])?;
    println!("Runtime GGX HDR calibration passed for 32 material and light settings");
    Ok(())
}

/// Compare editor preview and runtime lighting in linear HDR before compositing.
unsafe fn editor_material_parity_smoke(
    target: &mut GlHdrTarget,
    material_api: GlMaterialApi,
) -> Result<(), String> {
    use crate::{native::*, normal_preview};
    use gana_core::SceneLighting;

    const SIZE: i32 = 16;
    target.resize(SIZE as u32, SIZE as u32)?;
    let (buffers, draws, textures) = unsafe { draw_apis()? };
    let program = unsafe { GlMaterialProgram::new(material_api)? };
    let mut renderer = unsafe { GlSceneRenderer::new(buffers, draws, 1024 * 1024, 1024 * 1024)? };
    let mut textures = unsafe { GlTextureDevice::new(textures, 1024 * 1024) };
    let mesh = Mesh::new(
        vec![
            [-0.9, -0.9, -0.5],
            [0.9, -0.9, -0.5],
            [0.9, 0.9, -0.5],
            [-0.9, 0.9, -0.5],
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )?;
    let mesh = mesh.with_vertex_normals(vec![[0., 0.6, 0.8]; 4])?;
    let mut scene = Scene::default();
    let id = scene.add_asset(MeshAsset::new("Material parity".into(), mesh)?)?;
    let images = [
        [
            [0, 16, 240, 255],
            [255, 220, 8, 255],
            [32, 180, 64, 255],
            [210, 32, 160, 255],
        ],
        [
            [128, 128, 255, 255],
            [150, 128, 250, 255],
            [128, 145, 250, 255],
            [120, 130, 255, 255],
        ],
        [
            [255, 80, 20, 255],
            [255, 180, 240, 255],
            [255, 120, 90, 255],
            [255, 220, 180, 255],
        ],
        [
            [0, 0, 0, 255],
            [240, 60, 10, 255],
            [20, 80, 180, 255],
            [255, 200, 50, 255],
        ],
        [
            [40, 0, 0, 255],
            [220, 0, 0, 255],
            [100, 0, 0, 255],
            [180, 0, 0, 255],
        ],
    ]
    .map(|pixels| Texture::new(2, 2, pixels.into_iter().flatten().collect()))
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;
    let textured_mesh = Mesh::new(
        vec![
            [-0.9, -0.9, -0.5],
            [0.9, -0.9, -0.5],
            [0.9, 0.9, -0.5],
            [-0.9, 0.9, -0.5],
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )?
    .with_vertex_normals(vec![[0., 0.6, 0.8]; 4])?
    .with_materials(vec![Material::default()], vec![0, 0])?
    .with_textures(
        vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
        images.clone(),
        vec![Some(0)],
    )?
    .with_normal_textures(vec![Some(gana_core::NormalTexture {
        texture: 1,
        scale: 0.7,
    })])?
    .with_metallic_roughness_textures(vec![Some(2)])?
    .with_surface_textures(vec![SurfaceTextures {
        emissive: Some(3),
        occlusion: Some(gana_core::OcclusionTexture {
            texture: 4,
            strength: 0.7,
        }),
    }])?;
    let textured_id = scene.add_asset(MeshAsset::new("Textured parity".into(), textured_mesh)?)?;
    let mut image_ids = [0; 5];
    for (i, image) in images.iter().enumerate() {
        let usage = match i {
            0 | 3 => gana_core::TextureUsage::Color,
            1 => gana_core::TextureUsage::Normal,
            _ => gana_core::TextureUsage::Data,
        };
        image_ids[i] = crate::render::texture_resource_id(image, usage)
            .ok_or("Editor texture upload failed")?;
    }
    let active_texture: unsafe extern "system" fn(u32) = unsafe { load(b"glActiveTexture\0")? };
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(id),
        material: None,
        name: "Material parity".into(),
        transform: Transform::default(),
    });
    let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
    unsafe {
        glMatrixMode(0x1701);
        glPushMatrix();
        glLoadIdentity();
        glMatrixMode(0x1700);
        glPushMatrix();
        glLoadIdentity();
        for state in [0x0b71, 0x0b44, 0x0be2, 0x0c11, 0x0b90] {
            glDisable(state);
        }
        glColorMask(1, 1, 1, 1);
    }
    normal_preview::set_view_up([0., 1., 0.], 0.);
    normal_preview::set_surface_wetness(0.);
    let mut max_error = 0.0_f32;
    let mut reference_samples = [[0.0_f32; 3]; 2];
    let mut cloud_samples = [[0.0_f32; 3]; 2];
    let points = [
        gana_core::PointLight {
            position: [0.3, 0.1, 0.7],
            color: [1., 0.3, 0.1],
            intensity: 3.,
            radius: 4.,
        },
        gana_core::PointLight {
            position: [-0.8, 0.4, 0.2],
            color: [0.1, 0.4, 1.],
            intensity: 0.8,
            radius: 2.,
        },
    ];
    let spots = [
        gana_core::SpotLight {
            point: gana_core::PointLight {
                position: [-0.2, 0.3, 1.],
                color: [0.2, 1., 0.4],
                intensity: 5.,
                radius: 4.,
            },
            direction: [0.2, -0.3, -1.],
            inner_angle: 15.,
            outer_angle: 40.,
        },
        gana_core::SpotLight {
            point: gana_core::PointLight {
                position: [0.7, -0.4, 0.5],
                color: [1., 0.2, 0.3],
                intensity: 2.,
                radius: 3.,
            },
            direction: [-0.3, 0.1, -1.],
            inner_angle: 10.,
            outer_angle: 50.,
        },
    ];
    let result = (|| {
        for rotated in [false, true] {
            normal_preview::set_reflection_probe(
                None,
                crate::math::Camera {
                    position: crate::math::V3(0., 0., 0.),
                    yaw: if rotated { 0. } else { std::f32::consts::PI },
                    pitch: 0.,
                    roll: 0.,
                    ..Default::default()
                },
            );
            scene.objects[0].transform.rotation = [0., if rotated { 180. } else { 0. }, 0.];
            let world = |v: [f32; 3]| if rotated { [-v[0], v[1], -v[2]] } else { v };
            let view_projection = if rotated {
                std::array::from_fn(|i| match i {
                    0 | 10 => -1.,
                    5 | 15 => 1.,
                    _ => 0.,
                })
            } else {
                identity
            };
            for lighting in 0..4 {
                let active_points = if lighting == 1 || lighting == 3 {
                    &points[..]
                } else {
                    &[]
                };
                let active_spots = if lighting == 2 || lighting == 3 {
                    &spots[..]
                } else {
                    &[]
                };
                let wetness = if lighting == 3 { 0.6 } else { 0. };
                let world_points: Vec<_> = active_points
                    .iter()
                    .map(|p| gana_core::PointLight {
                        position: world(p.position),
                        ..*p
                    })
                    .collect();
                let world_spots: Vec<_> = active_spots
                    .iter()
                    .map(|s| gana_core::SpotLight {
                        point: gana_core::PointLight {
                            position: world(s.point.position),
                            ..s.point
                        },
                        direction: world(s.direction),
                        ..*s
                    })
                    .collect();
                normal_preview::set_point_lights(active_points, identity);
                normal_preview::set_spot_lights(active_spots, identity);
                normal_preview::set_surface_wetness(wetness);
                for textured in [false, true] {
                    scene.objects[0].mesh = Some(if textured { textured_id } else { id });
                    for (cloud_index, cloud_coverage) in [0., 0.7].into_iter().enumerate() {
                        for (ambient, reflection, intensity) in
                            [(0., 1., 0.), (0.18, 1., 1.), (1., 0., 2.), (0.5, 2., 0.5)]
                        {
                            let light = SceneLighting {
                                direction: [0.3, 0.5, 1.],
                                ambient,
                                intensity,
                                cloud_coverage,
                                environment: gana_core::EnvironmentLighting {
                                    reflection,
                                    ..Default::default()
                                },
                                fog: if lighting == 3 {
                                    gana_core::FogSettings {
                                        color: [0.2, 0.4, 0.6],
                                        density: 0.3,
                                        base_height: 0.1,
                                        falloff: 0.3,
                                    }
                                } else {
                                    Default::default()
                                },
                                ..Default::default()
                            };
                            for metallic in [0., 1.] {
                                for roughness in [0.15, 0.6, 1.] {
                                    let material = Material {
                                        base_color: [0.6, 0.25, 0.1, 1.],
                                        emissive: [0.1, 0.2, 0.3],
                                        metallic,
                                        roughness,
                                    };
                                    scene.objects[0].material = Some(material);
                                    if !crate::bloom::begin(SIZE, SIZE, false, false) {
                                        return Err(
                                            "Editor HDR target unavailable for material comparison"
                                                .into(),
                                        );
                                    }
                                    unsafe {
                                        glDisable(0x0b71);
                                        active_texture(0x84c0);
                                        if textured {
                                            glBindTexture(0x0de1, image_ids[0]);
                                        }
                                    }
                                    let preview = if textured {
                                        normal_preview::PreviewTextures {
                                            normal: Some(gana_core::NormalTexture {
                                                texture: 1,
                                                scale: 0.7,
                                            }),
                                            normal_id: Some(image_ids[1]),
                                            metallic_roughness_id: Some(image_ids[2]),
                                            emissive_id: Some(image_ids[3]),
                                            occlusion_id: Some(image_ids[4]),
                                            occlusion_strength: 0.7,
                                            has_base: true,
                                        }
                                    } else {
                                        Default::default()
                                    };
                                    if !normal_preview::enable(
                                        preview, material, light, None, false,
                                    ) {
                                        return Err("Editor material shader unavailable".into());
                                    }
                                    unsafe {
                                        glBegin(0x0007);
                                        glNormal3f(0., 0.6, 0.8);
                                        for (x, y, u, v) in [
                                            (-0.9, -0.9, 0., 0.),
                                            (0.9, -0.9, 1., 0.),
                                            (0.9, 0.9, 1., 1.),
                                            (-0.9, 0.9, 0., 1.),
                                        ] {
                                            glTexCoord2f(u, v);
                                            glVertex3f(x, y, -0.5);
                                        }
                                        glEnd();
                                    }
                                    normal_preview::disable();
                                    let mut editor = [0_f32; 4];
                                    unsafe {
                                        glReadPixels(
                                            8,
                                            8,
                                            1,
                                            1,
                                            0x1908,
                                            0x1406,
                                            editor.as_mut_ptr().cast(),
                                        )
                                    };
                                    crate::bloom::finish(
                                        0,
                                        0,
                                        SIZE,
                                        SIZE,
                                        gana_core::PostProcessing {
                                            bloom: false,
                                            ..Default::default()
                                        },
                                        [0.; 2],
                                    );
                                    target.begin()?;
                                    unsafe {
                                        glDisable(0x0b71);
                                        glClearColor(0., 0., 0., 0.);
                                        glClear(0x4000 | 0x0100);
                                    }
                                    let runtime_light = SceneLighting {
                                        direction: world(light.direction),
                                        ..light
                                    };
                                    let mut frame = MaterialFrame::from_scene_lighting(
                                        view_projection,
                                        [0.; 3],
                                        runtime_light,
                                    )?;
                                    frame.local_lights = gana_runtime::MaterialLocalLights::new(
                                        &world_points,
                                        &world_spots,
                                    )?;
                                    frame.surface_wetness = wetness;
                                    renderer.render_culled(
                                        &scene,
                                        &mut textures,
                                        &program,
                                        GlSceneView {
                                            max_instances: 16,
                                            material_frame: frame,
                                        },
                                    )?;
                                    let mut runtime = [0_f32; 4];
                                    unsafe {
                                        glReadPixels(
                                            8,
                                            8,
                                            1,
                                            1,
                                            0x1908,
                                            0x1406,
                                            runtime.as_mut_ptr().cast(),
                                        )
                                    };
                                    target.end([SIZE as u32; 2])?;
                                    if !rotated
                                        && lighting == 0
                                        && cloud_index == 0
                                        && ambient == 0.
                                        && metallic == 0.
                                        && roughness == 0.15
                                    {
                                        reference_samples[usize::from(textured)]
                                            .copy_from_slice(&runtime[..3]);
                                    }
                                    if !rotated
                                        && lighting == 0
                                        && !textured
                                        && ambient == 0.
                                        && metallic == 1.
                                        && roughness == 0.15
                                    {
                                        cloud_samples[cloud_index].copy_from_slice(&runtime[..3]);
                                    }
                                    if editor[3] < 0.99
                                        || runtime[3] < 0.99
                                        || runtime[0] <= 0.00001
                                    {
                                        return Err(format!("Material parity sample was not shaded: editor {editor:?}, runtime {runtime:?}"));
                                    }
                                    for i in 0..3 {
                                        max_error = max_error.max((editor[i] - runtime[i]).abs());
                                    }
                                    if (0..3).any(|i| {
                                        !editor[i].is_finite()
                                            || !runtime[i].is_finite()
                                            || (editor[i] - runtime[i]).abs()
                                                > 0.004 + runtime[i].abs() * 0.02
                                    }) {
                                        return Err(format!("Material parity mismatch rotated {rotated}, lighting {lighting}, clouds {cloud_coverage}, textured {textured}, ambient {ambient}, reflection {reflection}, metallic {metallic}, roughness {roughness}: editor {editor:?}, runtime {runtime:?}"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    })();
    normal_preview::set_point_lights(&[], identity);
    normal_preview::set_spot_lights(&[], identity);
    normal_preview::set_surface_wetness(0.);
    unsafe {
        glMatrixMode(0x1700);
        glPopMatrix();
        glMatrixMode(0x1701);
        glPopMatrix();
        glMatrixMode(0x1700);
        glEnable(0x0b71);
    }
    result?;
    if (0..3).all(|i| (cloud_samples[0][i] - cloud_samples[1][i]).abs() < 0.001) {
        return Err(format!(
            "Cloud reflection did not change the sample: {cloud_samples:?}"
        ));
    }
    println!("Clear and cloudy reflection HDR samples {cloud_samples:?}");
    if (0..3).all(|i| (reference_samples[0][i] - reference_samples[1][i]).abs() < 0.01) {
        return Err(format!(
            "Textured material did not change the shaded sample: {reference_samples:?}"
        ));
    }
    println!("Untextured and textured HDR reference samples {reference_samples:?}");
    println!("Editor and runtime material HDR response agrees across 768 settings, maximum absolute error {max_error:.6}");
    Ok(())
}

/// Compare the bounded uniform path with a clustered frame containing more
/// than four lights, then restore the uniform path on the same program.
unsafe fn clustered_light_smoke(
    target: &GlHdrTarget,
    mapper: &GlToneMapper,
    material_api: GlMaterialApi,
    width: i32,
    height: i32,
) -> Result<(), String> {
    use gana_core::{PointLight, SpotLight};
    use gana_runtime::{
        ClusteredLightFrame, GlCameraClusterAction, GlCameraClusterConfig, GlClusterApi,
        GlClusteredLights, MaterialLocalLights,
    };
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    let api = GlClusterApi {
        gen_buffers: gl!("glGenBuffers", Gen),
        delete_buffers: gl!("glDeleteBuffers", Delete),
        bind_buffer: gl!("glBindBuffer", Bind),
        buffer_data: gl!(
            "glBufferData",
            unsafe extern "system" fn(u32, isize, *const c_void, u32)
        ),
        buffer_sub_data: gl!(
            "glBufferSubData",
            unsafe extern "system" fn(u32, isize, isize, *const c_void)
        ),
        gen_textures: crate::native::glGenTextures,
        delete_textures: crate::native::glDeleteTextures,
        bind_texture: crate::native::glBindTexture,
        tex_buffer: gl!("glTexBuffer", unsafe extern "system" fn(u32, u32, u32)),
        active_texture: gl!("glActiveTexture", unsafe extern "system" fn(u32)),
        get_integer: crate::native::glGetIntegerv,
        get_error: glGetError,
    };
    let (buffers, draws, textures) = unsafe { draw_apis()? };
    let mut program = unsafe { GlMaterialProgram::new(material_api)? };
    let mut renderer = unsafe { GlSceneRenderer::new(buffers, draws, 1024 * 1024, 1024 * 1024)? };
    let mut textures = unsafe { GlTextureDevice::new(textures, 1024 * 1024) };
    let mesh = Mesh::new(
        vec![[-0.9, -0.9, 0.], [0.9, -0.9, 0.], [0., 0.9, 0.]],
        vec![[0, 1, 2]],
    )?;
    let mut scene = Scene::default();
    let id = scene.add_asset(MeshAsset::new("cluster triangle".into(), mesh)?)?;
    scene.objects.push(SceneObject {
        id: 1,
        mesh: Some(id),
        parent: None,
        material: None,
        name: "cluster triangle".into(),
        transform: Transform::default(),
    });
    let point = PointLight {
        position: [0., 0., 1.],
        color: [1., 0., 0.],
        intensity: 0.3,
        radius: 4.,
    };
    let spot = SpotLight {
        point: PointLight {
            color: [0., 1., 0.],
            ..point
        },
        direction: [0., 0., -1.],
        ..Default::default()
    };
    let frame = MaterialFrame {
        view_projection: [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ],
        eye: [0., 0., 2.],
        light_direction: [0., 0., 1.],
        light_color: [0.; 3],
        ambient_color: [0.; 3],
        sky_color: [0.; 3],
        ground_color: [0.; 3],
        environment_reflection: 0.,
        cloud_coverage: 0.,
        fog: Default::default(),
        surface_wetness: 0.,
        local_lights: MaterialLocalLights::new(&[point], &[])?,
    };
    let mut pixels = [[0u8; 4]; 13];
    for (pass, pixel) in pixels.iter_mut().enumerate() {
        if matches!(pass, 1 | 4 | 5) {
            let origin = if pass == 5 { [10.; 3] } else { [-2.; 3] };
            let points = if pass == 1 {
                vec![point; 5]
            } else {
                vec![point]
            };
            let snapshot = if pass == 5 {
                ClusteredLightFrame::build(origin, 1., [4; 3], &points, &[spot])?
            } else {
                ClusteredLightFrame::around([0.; 3], 1., [4; 3], &points, &[spot])?
            };
            if pass == 1 && unsafe { GlClusteredLights::with_budget(api, &snapshot, 0) }.is_ok() {
                return Err("Cluster light upload accepted an insufficient budget".into());
            }
            if pass == 1 {
                let dim_points = [PointLight {
                    intensity: 0.1,
                    ..point
                }; 5];
                let initial = ClusteredLightFrame::build(origin, 1., [4; 3], &dim_points, &[spot])?;
                let gpu = unsafe { GlClusteredLights::new(api, &initial)? };
                program.set_clustered_lights(Some(gpu));
                let wrong_size = ClusteredLightFrame::build(origin, 1., [1; 3], &[], &[])?;
                if program.update_clustered_lights(&wrong_size).is_ok() {
                    return Err("Cluster update accepted mismatched buffer sizes".into());
                }
                program.update_clustered_lights(&snapshot)?;
            } else {
                let gpu = unsafe { GlClusteredLights::new(api, &snapshot)? };
                if gpu.bytes() == 0 {
                    return Err("Cluster light upload reported no payload".into());
                }
                program.set_clustered_lights(Some(gpu));
            }
        } else if pass < 6 {
            program.set_clustered_lights(None);
        }
        if pass >= 6 {
            if pass == 6 {
                unsafe {
                    program.enable_camera_clusters(
                        api,
                        GlCameraClusterConfig {
                            cell_size: 1.,
                            dimensions: [4; 3],
                            byte_budget: 1024 * 1024,
                        },
                    )?
                };
            }
            if pass == 8 {
                let invalid = PointLight {
                    radius: 0.,
                    ..point
                };
                if program
                    .prepare_camera_clusters([0.; 3], &[invalid], &[spot])
                    .is_ok()
                {
                    return Err("Camera light preparation accepted an invalid light".into());
                }
            }
            let camera = match pass {
                7 => [0.1; 3],
                12 => [1.1, 0., 0.],
                _ => [0.; 3],
            };
            let light = if pass == 10 {
                PointLight {
                    intensity: 0.1,
                    ..point
                }
            } else {
                point
            };
            let stats = program.prepare_camera_clusters(camera, &[light; 5], &[spot])?;
            let expected = match pass {
                7 | 9 => stats.action == GlCameraClusterAction::Reused,
                10 | 11 => stats.action == GlCameraClusterAction::ShadingUpdated,
                12 => stats.action != GlCameraClusterAction::Reused,
                _ => stats.action == GlCameraClusterAction::Allocated,
            };
            if !expected
                || stats.payload_bytes == 0
                || stats.grid.cells != 64
                || stats.grid.occupied_cells == 0
                || stats.grid.max_lights_per_cell != 6
            {
                return Err(format!("Unexpected camera cluster preparation: {stats:?}"));
            }
        }
        let mut frame = frame;
        if pass >= 3 {
            frame.local_lights = MaterialLocalLights::new(&[point], &[spot])?;
        }
        let clear_buffer = gl!(
            "glClearBufferfv",
            unsafe extern "system" fn(u32, i32, *const f32)
        );
        target.begin()?;
        unsafe {
            for state in [0x0b71, 0x0b44, 0x0be2, 0x0c11, 0x0b90] {
                crate::native::glDisable(state);
            }
            crate::native::glColorMask(1, 1, 1, 1);
            let clear = [0f32; 4];
            clear_buffer(0x1800, 0, clear.as_ptr());
        }
        renderer.render_culled(
            &scene,
            &mut textures,
            &program,
            GlSceneView {
                max_instances: 16,
                material_frame: frame,
            },
        )?;
        target.end([width as u32, height as u32])?;
        mapper.composite(target, ToneMapper::default(), true)?;
        unsafe {
            glFinish();
            glReadPixels(
                width / 2,
                height / 2,
                1,
                1,
                0x1908,
                0x1401,
                pixel.as_mut_ptr().cast(),
            );
        }
    }
    if pixels[1][0] <= pixels[0][0].saturating_add(10)
        || pixels[1][1] <= pixels[0][1].saturating_add(10)
        || pixels[0]
            .iter()
            .zip(pixels[2])
            .any(|(a, b)| a.abs_diff(b) > 2)
        || [4, 5].into_iter().any(|i| {
            pixels[3]
                .iter()
                .zip(pixels[i])
                .any(|(a, b)| a.abs_diff(b) > 2)
        })
        || [6, 7, 8, 9, 11, 12].into_iter().any(|i| {
            pixels[1]
                .iter()
                .zip(pixels[i])
                .any(|(a, b)| a.abs_diff(b) > 2)
        })
        || pixels[10][0] >= pixels[1][0]
        || [6, 7, 8, 9, 11].into_iter().any(|i| {
            pixels[1]
                .iter()
                .zip(pixels[i])
                .any(|(a, b)| a.abs_diff(b) > 2)
        })
        || pixels[10][0] >= pixels[1][0]
    {
        return Err(format!(
            "Clustered light pixel comparison failed: {pixels:?}"
        ));
    }
    println!("Runtime clustered lighting smoke passed with pixel samples {pixels:?}");
    Ok(())
}
unsafe fn sentinel_program() -> Result<u32, String> {
    type CreateShader = unsafe extern "system" fn(u32) -> u32;
    type ShaderSource = unsafe extern "system" fn(u32, i32, *const *const u8, *const i32);
    type CompileShader = unsafe extern "system" fn(u32);
    type ShaderIv = unsafe extern "system" fn(u32, u32, *mut i32);
    type DeleteShader = unsafe extern "system" fn(u32);
    type CreateProgram = unsafe extern "system" fn() -> u32;
    type AttachShader = unsafe extern "system" fn(u32, u32);
    type LinkProgram = unsafe extern "system" fn(u32);
    type ProgramIv = unsafe extern "system" fn(u32, u32, *mut i32);
    type DeleteProgram = unsafe extern "system" fn(u32);
    let create_shader = unsafe { load::<CreateShader>(b"glCreateShader\0")? };
    let shader_source = unsafe { load::<ShaderSource>(b"glShaderSource\0")? };
    let compile_shader = unsafe { load::<CompileShader>(b"glCompileShader\0")? };
    let get_shader_iv = unsafe { load::<ShaderIv>(b"glGetShaderiv\0")? };
    let delete_shader = unsafe { load::<DeleteShader>(b"glDeleteShader\0")? };
    let create_program = unsafe { load::<CreateProgram>(b"glCreateProgram\0")? };
    let attach_shader = unsafe { load::<AttachShader>(b"glAttachShader\0")? };
    let link_program = unsafe { load::<LinkProgram>(b"glLinkProgram\0")? };
    let get_program_iv = unsafe { load::<ProgramIv>(b"glGetProgramiv\0")? };
    let delete_program = unsafe { load::<DeleteProgram>(b"glDeleteProgram\0")? };

    let sources = [
        (
            0x8b31,
            b"#version 330 core\nvoid main(){gl_Position=vec4(0.0);}".as_slice(),
        ),
        (
            0x8b30,
            b"#version 330 core\nout vec4 color; void main(){color=vec4(1.0);}".as_slice(),
        ),
    ];
    let mut shaders = [0; 2];
    for (index, (kind, source)) in sources.into_iter().enumerate() {
        shaders[index] = unsafe { create_shader(kind) };
        if shaders[index] == 0 {
            for shader in shaders.into_iter().filter(|shader| *shader != 0) {
                unsafe { delete_shader(shader) };
            }
            return Err("Could not create GPU state sentinel shader".into());
        }
        let source_ptr = source.as_ptr();
        let source_len = source.len() as i32;
        unsafe {
            shader_source(shaders[index], 1, &source_ptr, &source_len);
            compile_shader(shaders[index]);
        }
        let mut compiled = 0;
        unsafe { get_shader_iv(shaders[index], 0x8b81, &mut compiled) };
        if compiled == 0 {
            for shader in shaders.into_iter().filter(|shader| *shader != 0) {
                unsafe { delete_shader(shader) };
            }
            return Err("Could not compile GPU state sentinel shader".into());
        }
    }
    let program = unsafe { create_program() };
    if program == 0 {
        for shader in shaders {
            unsafe { delete_shader(shader) };
        }
        return Err("Could not create GPU state sentinel program".into());
    }
    unsafe {
        for shader in shaders {
            attach_shader(program, shader);
        }
        link_program(program);
        for shader in shaders {
            delete_shader(shader);
        }
    }
    let mut linked = 0;
    unsafe { get_program_iv(program, 0x8b82, &mut linked) };
    if linked == 0 {
        unsafe { delete_program(program) };
        return Err("Could not link GPU state sentinel program".into());
    }
    Ok(program)
}

unsafe fn srgb_output() -> Result<(u32, u32), String> {
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Bind = unsafe extern "system" fn(u32, u32);
    type Attach = unsafe extern "system" fn(u32, u32, u32, u32, i32);
    type Check = unsafe extern "system" fn(u32) -> u32;
    let gen_framebuffers = unsafe { load::<Gen>(b"glGenFramebuffers\0")? };
    let bind_framebuffer = unsafe { load::<Bind>(b"glBindFramebuffer\0")? };
    let attach_texture = unsafe { load::<Attach>(b"glFramebufferTexture2D\0")? };
    let check = unsafe { load::<Check>(b"glCheckFramebufferStatus\0")? };
    let mut framebuffer = 0;
    let mut texture = 0;
    let (mut previous_framebuffer, mut previous_texture) = (0, 0);
    unsafe {
        crate::native::glGetIntegerv(0x8ca6, &mut previous_framebuffer);
        crate::native::glGetIntegerv(0x8069, &mut previous_texture);
        gen_framebuffers(1, &mut framebuffer);
        crate::native::glGenTextures(1, &mut texture);
        crate::native::glBindTexture(0x0de1, texture);
        crate::native::glTexImage2D(0x0de1, 0, 0x8c43, 8, 8, 0, 0x1908, 0x1401, std::ptr::null());
        crate::native::glTexParameteri(0x0de1, 0x2801, 0x2601);
        crate::native::glTexParameteri(0x0de1, 0x2800, 0x2601);
        bind_framebuffer(0x8d40, framebuffer);
        attach_texture(0x8d40, 0x8ce0, 0x0de1, texture, 0);
    }
    let status = unsafe { check(0x8d40) };
    let error = unsafe { crate::native::glGetError() };
    unsafe {
        bind_framebuffer(0x8d40, previous_framebuffer as u32);
        crate::native::glBindTexture(0x0de1, previous_texture as u32);
    }
    if framebuffer == 0 || texture == 0 || status != 0x8cd5 || error != 0 {
        unsafe {
            let delete: unsafe extern "system" fn(i32, *const u32) =
                load::<unsafe extern "system" fn(i32, *const u32)>(b"glDeleteFramebuffers\0")?;
            if framebuffer != 0 {
                delete(1, &framebuffer);
            }
            crate::native::glDeleteTextures(1, &texture);
        }
        return Err(format!(
            "sRGB output framebuffer incomplete (status 0x{status:04x}, GL error 0x{error:04x})"
        ));
    }
    Ok((framebuffer, texture))
}

unsafe fn time_composites(
    mapper: &GlToneMapper,
    target: &GlHdrTarget,
    width: i32,
    height: i32,
) -> Result<(u64, u64), String> {
    type Gen = unsafe extern "system" fn(i32, *mut u32);
    type Delete = unsafe extern "system" fn(i32, *const u32);
    type Begin = unsafe extern "system" fn(u32, u32);
    type End = unsafe extern "system" fn(u32);
    type Result64 = unsafe extern "system" fn(u32, u32, *mut u64);
    const COUNT: usize = 24;
    let bind_framebuffer =
        unsafe { load::<unsafe extern "system" fn(u32, u32)>(b"glBindFramebuffer\0")? };
    let gen = unsafe { load::<Gen>(b"glGenQueries\0")? };
    let delete = unsafe { load::<Delete>(b"glDeleteQueries\0")? };
    let begin = unsafe { load::<Begin>(b"glBeginQuery\0")? };
    let end = unsafe { load::<End>(b"glEndQuery\0")? };
    let get_result = unsafe { load::<Result64>(b"glGetQueryObjectui64v\0")? };
    let mut queries = [0; COUNT];
    unsafe {
        gen(COUNT as i32, queries.as_mut_ptr());
        bind_framebuffer(0x8d40, 0);
        crate::native::glViewport(0, 0, width, height);
        crate::native::glDisable(0x8db9);
        crate::native::glColorMask(1, 1, 1, 1);
        for state in [0x0b71, 0x0be2, 0x0c11, 0x0b90, 0x0b44, 0x8c89] {
            crate::native::glDisable(state);
        }
    }
    if queries.contains(&0) {
        unsafe { delete(COUNT as i32, queries.as_ptr()) };
        return Err("Could not allocate GPU timer queries".into());
    }
    let tone = ToneMapper::default();
    for query in queries {
        unsafe { begin(0x88bf, query) };
        mapper.composite(target, tone, false)?;
        unsafe { end(0x88bf) };
    }
    unsafe { glFinish() };
    let mut times = Vec::with_capacity(COUNT);
    for query in queries {
        let mut nanos = 0;
        unsafe { get_result(query, 0x8866, &mut nanos) };
        times.push(nanos);
    }
    unsafe { delete(COUNT as i32, queries.as_ptr()) };
    if unsafe { crate::native::glGetError() } != 0 || times.contains(&0) {
        return Err("GPU tone-map timer query returned no usable samples".into());
    }
    times.sort_unstable();
    Ok((times[0], (times[COUNT / 2 - 1] + times[COUNT / 2]) / 2))
}

/// Exercise runtime mesh upload, instancing, multiple material textures, HDR
/// storage and the compositor on the editor's current context.
unsafe fn mesh_to_hdr_smoke(
    target: &mut GlHdrTarget,
    mapper: &GlToneMapper,
    material_api: GlMaterialApi,
    width: i32,
    height: i32,
) -> Result<([u8; 4], [u8; 4]), String> {
    let (buffer_api, draw_api, texture_api) = unsafe { draw_apis()? };
    let material_program = unsafe { GlMaterialProgram::new(material_api)? };
    let mut renderer =
        unsafe { GlSceneRenderer::new(buffer_api, draw_api, 1024 * 1024, 1024 * 1024)? };
    let mut textures = unsafe { GlTextureDevice::new(texture_api, 1024 * 1024) };
    // Exercise real GL deletion and frame protection with a one-texture budget.
    {
        use gana_core::TextureUsage;
        use gana_runtime::SurfaceTextureKey;
        let mut cache = unsafe { GlTextureDevice::new(texture_api, 20) };
        let first = Texture::new(2, 2, vec![32; 16])?;
        let second = Texture::new(2, 2, vec![64; 16])?;
        let key = |image: &Texture| SurfaceTextureKey {
            content: image.content_id(),
            usage: TextureUsage::Color,
        };
        cache.begin_frame();
        cache.ensure(key(&first), &first)?;
        if cache.ensure(key(&second), &second).is_ok() {
            return Err("GPU texture cache evicted a current-frame texture".into());
        }
        cache.begin_frame();
        cache.ensure(key(&second), &second)?;
        if cache.name(key(&first)).is_some() || cache.memory().evictions != 1 {
            return Err("GPU texture cache did not reclaim the old frame".into());
        }
    }
    let red_material = Material {
        base_color: [0.5, 0.2, 0.1, 1.0],
        emissive: [0.8, 0.05, 0.02],
        ..Material::default()
    };
    let green_material = Material {
        base_color: [0.1, 0.5, 0.2, 1.0],
        emissive: [0.02, 0.8, 0.05],
        ..Material::default()
    };
    let mesh = Mesh::new(
        vec![
            [-0.95, -0.8, 0.0],
            [-0.05, -0.8, 0.0],
            [-0.5, 0.8, 0.0],
            [0.05, -0.8, 0.0],
            [0.95, -0.8, 0.0],
            [0.5, 0.8, 0.0],
        ],
        vec![[0, 1, 2], [3, 4, 5]],
    )?
    .with_materials(vec![red_material, green_material], vec![0, 1])?;
    let mesh = mesh
        .with_textures(
            vec![[0.0, 0.0]; 6],
            vec![
                Texture::new(4, 4, [128, 255, 255, 255].repeat(16))?,
                Texture::new(4, 4, [255, 128, 255, 255].repeat(16))?,
            ],
            vec![None, None],
        )?
        .with_surface_textures(vec![
            SurfaceTextures {
                emissive: Some(0),
                ..SurfaceTextures::default()
            },
            SurfaceTextures {
                emissive: Some(1),
                ..SurfaceTextures::default()
            },
        ])?;
    let mut scene = Scene::default();
    let mesh_id = scene.add_asset(MeshAsset::new("smoke triangle".into(), mesh)?)?;
    for (id, position, scale) in [
        (1, [0.0, 0.0, 0.0], 1.0),
        (2, [-0.82, 0.0, 0.0], 0.3),
        (3, [0.82, 0.0, 0.0], 0.3),
        (4, [4.0, 0.0, 0.0], 1.0),
    ] {
        scene.objects.push(SceneObject {
            id,
            parent: None,
            mesh: Some(mesh_id),
            material: None,
            name: format!("smoke instance {id}"),
            transform: Transform {
                position,
                scale: [scale; 3],
                ..Transform::default()
            },
        });
    }
    let frame = MaterialFrame {
        view_projection: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        eye: [0.0, 0.0, 2.0],
        light_direction: [0.0, 0.0, 1.0],
        light_color: [0.0; 3],
        ambient_color: [0.0; 3],
        sky_color: [0.0; 3],
        ground_color: [0.0; 3],
        environment_reflection: 0.0,
        cloud_coverage: 0.0,
        fog: Default::default(),
        surface_wetness: 0.,
        local_lights: Default::default(),
    };
    target.begin()?;
    unsafe {
        crate::native::glDisable(0x0b71);
        crate::native::glDisable(0x0b44);
        crate::native::glColorMask(1, 1, 1, 1);
        let clear = [0.0_f32; 4];
        let clear_buffer: unsafe extern "system" fn(u32, i32, *const f32) =
            load(b"glClearBufferfv\0")?;
        clear_buffer(0x1800, 0, clear.as_ptr());
    }
    let rendered = renderer.render_culled(
        &scene,
        &mut textures,
        &material_program,
        GlSceneView {
            max_instances: 128,
            material_frame: frame,
        },
    )?;
    let culling = rendered.culling;
    if culling.broadphase_candidates != 3
        || culling.broadphase_rejected != 1
        || culling.tested_objects != 3
        || culling.culled_objects != 0
        || culling.visible_instances != 3
        || culling.draw_batches != 1
    {
        return Err(format!(
            "Runtime frustum culling statistics were unexpected: {culling:?}"
        ));
    }
    let scene_frame = rendered.scene;
    let stats = scene_frame.draws;
    if stats.draw_calls != 2 || stats.submitted_instances != 6 || stats.triangles != 6 {
        return Err(format!(
            "Runtime mesh draw statistics were unexpected: {stats:?}"
        ));
    }
    if scene_frame.meshes.uploaded != 1 || scene_frame.memory.resident_meshes != 1 {
        return Err(format!(
            "Runtime scene mesh upload was unexpected: {scene_frame:?}"
        ));
    }
    target.end([width as u32, height as u32])?;
    unsafe {
        crate::native::glDisable(0x8db9);
        crate::native::glDisable(0x0b71);
        crate::native::glDisable(0x0be2);
        crate::native::glDisable(0x0c11);
        crate::native::glDisable(0x0b90);
        crate::native::glDisable(0x0b44);
        crate::native::glDisable(0x8c89);
        crate::native::glColorMask(1, 1, 1, 1);
    }
    mapper.composite(target, ToneMapper::new(0.0)?, true)?;
    unsafe { glFinish() };
    let mut left_pixel = [0_u8; 4];
    let mut right_pixel = [0_u8; 4];
    unsafe {
        glReadPixels(
            width * 3 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            left_pixel.as_mut_ptr().cast(),
        );
        glReadPixels(
            width * 7 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            right_pixel.as_mut_ptr().cast(),
        );
    }
    let red_texel = 128.0_f32 / 255.0;
    let texel_linear = ((red_texel + 0.055) / 1.055).powf(2.4);
    let tone = ToneMapper::new(0.0)?;
    let expected_left = tone.map_srgb([0.8 * texel_linear, 0.05, 0.02])?;
    let expected_right = tone.map_srgb([0.02, 0.8 * texel_linear, 0.05])?;
    let matches = |pixel: &[u8; 4], expected: [f32; 3]| {
        pixel[..3]
            .iter()
            .zip(expected)
            .all(|(actual, reference)| actual.abs_diff(expected_byte(reference)) <= 4)
            && pixel[3] == 255
    };
    if !matches(&left_pixel, expected_left) || !matches(&right_pixel, expected_right) {
        return Err(format!(
            "Runtime multi-material pixels {left_pixel:?} / {right_pixel:?} differ from CPU references {expected_left:?} / {expected_right:?}"
        ));
    }
    let retained_textures = textures.retain_scene(&scene)?;
    if retained_textures != 0 || textures.bytes() != 168 || textures.len() != 2 {
        return Err(format!(
            "Runtime scene texture cache discarded live images: removed {retained_textures}, bytes {}, entries {}",
            textures.bytes(),
            textures.len()
        ));
    }

    target.begin()?;
    unsafe {
        let clear = [0.0_f32; 4];
        let clear_buffer: unsafe extern "system" fn(u32, i32, *const f32) =
            load(b"glClearBufferfv\0")?;
        clear_buffer(0x1800, 0, clear.as_ptr());
    }
    let cached = renderer.render_culled(
        &scene,
        &mut textures,
        &material_program,
        GlSceneView {
            max_instances: 128,
            material_frame: frame,
        },
    )?;
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut repeated_left = [0_u8; 4];
    let mut repeated_right = [0_u8; 4];
    unsafe {
        glReadPixels(
            width * 3 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            repeated_left.as_mut_ptr().cast(),
        );
        glReadPixels(
            width * 7 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            repeated_right.as_mut_ptr().cast(),
        );
    }
    if cached.culling != culling
        || cached.scene.meshes.uploaded != 0
        || cached.scene.meshes.reused != 1
        || cached.scene.memory.resident_meshes != 1
        || textures.bytes() != 168
        || repeated_left != left_pixel
        || repeated_right != right_pixel
    {
        return Err(format!(
            "Runtime scene cache/repeat rendering changed: {cached:?}"
        ));
    }
    let mut stream = SurfaceMipStream::new(136);
    let mut streamed_gpu = unsafe { GlMipTextureDevice::new(texture_api, 136) };
    let mesh = &scene.assets[0].mesh;
    stream.begin_frame();
    for slot in 0..mesh.materials().len() {
        let surface = gana_runtime::resolve_render_surface(mesh, Some(slot as u32), None);
        for upload in stream.register(mesh, surface)? {
            streamed_gpu.install(&upload)?;
        }
        stream.request(mesh, surface, [4., 4.], 1.)?;
    }
    let uploads = stream.update(2);
    if uploads.len() != 2 {
        return Err("Runtime mip stream did not refine both textures".into());
    }
    for upload in &uploads {
        streamed_gpu.install(upload)?;
    }
    let frustum = ViewFrustum::from_view_projection(frame.view_projection)?;
    let batches = RenderBatcher::default().build_in_frustum(&scene, frame.eye, &frustum, 128)?;
    target.begin()?;
    unsafe {
        let clear = [0.0_f32; 4];
        let clear_buffer: unsafe extern "system" fn(u32, i32, *const f32) =
            load(b"glClearBufferfv\0")?;
        clear_buffer(0x1800, 0, clear.as_ptr());
    }
    let mut projected = |_: &Mesh, _: gana_runtime::RenderSurface| [4., 4.];
    let streamed = renderer.render_streamed(
        &scene,
        &batches,
        &mut GlStreamedSurfaceBindings {
            device: &streamed_gpu,
            stream: &stream,
            projected_pixels: &mut projected,
        },
        &material_program,
        &frame,
    )?;
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut streamed_left = [0_u8; 4];
    let mut streamed_right = [0_u8; 4];
    unsafe {
        glReadPixels(
            width * 3 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            streamed_left.as_mut_ptr().cast(),
        );
        glReadPixels(
            width * 7 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            streamed_right.as_mut_ptr().cast(),
        );
    }
    if streamed.draws != stats || streamed_left != left_pixel || streamed_right != right_pixel {
        return Err(format!("Streamed scene differs from full textures: {streamed_left:?} / {streamed_right:?}, {streamed:?}"));
    }
    println!(
        "Runtime streamed mip smoke passed with {} GPU payload bytes",
        streamed_gpu.bytes()
    );
    let mut projection = TextureProjection::default();
    projection.update_detailed(
        &scene,
        &batches,
        frame.view_projection,
        [width as u32, height as u32],
        32,
    )?;
    let mut coordinated = unsafe { GlSurfaceMipStream::new(texture_api, 136) };
    let mut archive_sources = 0;
    let mip_workers = std::sync::Arc::new(gana_runtime::TextureMipWorkers::new(2, 8)?);
    coordinated.prepare_projected_with_sources(&scene, &batches, &projection, |key, image| {
        let mut bytes = Vec::new();
        gana_assets::write_texture_mip_archive(&mut bytes, image, key.usage)?;
        let archive = gana_assets::TextureMipArchive::open(std::io::Cursor::new(bytes))?;
        archive_sources += 1;
        let source = std::sync::Arc::new(gana_assets::ArchiveMipSource::new(archive));
        Ok(std::sync::Arc::new(
            gana_runtime::AsyncTextureMipSource::with_workers(
                source,
                key.usage,
                4,
                1024,
                mip_workers.clone(),
            )?,
        ))
    })?;
    if archive_sources != 2 {
        return Err("Projected mip stream did not resolve both archive sources".into());
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut uploads = 0;
    while uploads < 4 {
        uploads += coordinated.update(4 - uploads)?;
        if std::time::Instant::now() >= deadline {
            return Err("Projected mip prefetch timed out".into());
        }
        if uploads < 4 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    if coordinated.gpu_bytes() != 136 {
        return Err("Projected mip stream did not upload the expected levels".into());
    }
    target.begin()?;
    unsafe {
        let clear = [0.0_f32; 4];
        let clear_buffer: unsafe extern "system" fn(u32, i32, *const f32) =
            load(b"glClearBufferfv\0")?;
        clear_buffer(0x1800, 0, clear.as_ptr());
    }
    let projected = renderer.render_projected(
        &scene,
        &batches,
        &coordinated,
        &projection,
        &material_program,
        &frame,
    )?;
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut projected_left = [0_u8; 4];
    let mut projected_right = [0_u8; 4];
    unsafe {
        glReadPixels(
            width * 3 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            projected_left.as_mut_ptr().cast(),
        );
        glReadPixels(
            width * 7 / 10,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            projected_right.as_mut_ptr().cast(),
        );
    }
    if projected.draws != stats || projected_left != left_pixel || projected_right != right_pixel {
        return Err("Projected mip rendering differs from full textures".into());
    }
    println!("Runtime projected archive mip smoke passed");
    // Authored water waves must affect runtime lighting and reset with an empty spectrum.
    {
        let original_size = target.size();
        target.resize(128, 128)?;
        let mut water = Scene::default();
        let id = water.add_asset(MeshAsset::new(
            "Water smoke".into(),
            gana_core::water_mesh()?,
        )?)?;
        water.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(id),
            material: None,
            name: "Water".into(),
            transform: Transform {
                rotation: [90., 0., 0.],
                scale: [1.8; 3],
                ..Transform::default()
            },
        });
        let water_frame = MaterialFrame {
            eye: [0., -1., 2.],
            light_direction: [0.5, 0.3, 1.],
            light_color: [1.; 3],
            ambient_color: [0.7; 3],
            sky_color: [0.7; 3],
            ground_color: [0.3; 3],
            environment_reflection: 1.,
            ..frame
        };
        let batches = RenderBatcher::default().build(&water, water_frame.eye, |_| true, 128)?;
        let mut samples = Vec::new();
        for (waves, coverage) in [
            (gana_core::WaterWaves::new(vec![])?, 0.),
            (gana_core::WaterWaves::gentle(), 0.),
            (gana_core::WaterWaves::new(vec![])?, 0.),
            (gana_core::WaterWaves::new(vec![])?, 1.),
        ] {
            water.water_waves = waves;
            water.lighting.cloud_coverage = coverage;
            target.begin()?;
            unsafe {
                let clear: unsafe extern "system" fn(u32, i32, *const f32) =
                    load(b"glClearBufferfv\0")?;
                clear(0x1800, 0, [0.0_f32; 4].as_ptr());
                clear(0x1801, 0, [1.0_f32].as_ptr());
            }
            renderer.render(
                &water,
                &batches,
                &mut textures,
                &material_program,
                &water_frame,
            )?;
            target.end([width as u32, height as u32])?;
            mapper.composite(target, ToneMapper::new(0.)?, true)?;
            let mut pixels = [0u8; 16 * 16 * 4];
            unsafe {
                glReadPixels(
                    width / 2 - 8,
                    height / 2 - 8,
                    16,
                    16,
                    0x1908,
                    0x1401,
                    pixels.as_mut_ptr().cast(),
                );
            }
            samples.push(pixels);
        }
        target.resize(original_size[0], original_size[1])?;
        if samples[0] == samples[1] || samples[0] != samples[2] {
            return Err("Runtime water wave shading or reset did not render correctly".into());
        }
        if samples[2] == samples[3] {
            return Err("Runtime water cloud reflection did not render correctly".into());
        }
        println!("Runtime authored water wave shading and reset smoke passed");
    }
    // Exercise the integrated world path with a terrain plane facing the camera.
    let field = gana_core::HeightField::flat(9, 9, 0.2, 0.)?;
    let mut terrain_scene = Scene::default();
    let terrain_id =
        terrain_scene.add_asset(MeshAsset::new("Smoke terrain".into(), field.to_mesh()?)?)?;
    terrain_scene.terrains.push(gana_core::TerrainAsset {
        mesh: terrain_id,
        field,
    });
    terrain_scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(terrain_id),
        material: None,
        name: "Terrain".into(),
        transform: Transform {
            rotation: [90., 0., 0.],
            ..Transform::default()
        },
    });
    let terrain_frame = MaterialFrame {
        ambient_color: [1.; 3],
        sky_color: [1.; 3],
        ground_color: [1.; 3],
        ..frame
    };
    let terrain_view = gana_runtime::WorldTerrainView {
        camera: terrain_frame.eye,
        view_projection: terrain_frame.view_projection,
        radius: 10.,
        lod: gana_core::TerrainLodView {
            vertical_fov: 1.,
            viewport_height: height as u32,
            max_pixels: 2.,
        },
        max_new_chunks: 8,
        max_instances: 128,
    };
    let mut terrain = gana_runtime::SceneTerrain::new(4)?;
    target.begin()?;
    unsafe {
        let clear: unsafe extern "system" fn(u32, i32, *const f32) = load(b"glClearBufferfv\0")?;
        clear(0x1800, 0, [0.0_f32; 4].as_ptr());
    }
    let (terrain_draw, terrain_stats) = renderer.render_world(
        &terrain_scene,
        &mut terrain,
        terrain_view,
        &mut textures,
        &material_program,
        &terrain_frame,
    )?;
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut terrain_pixel = [0u8; 4];
    unsafe {
        glReadPixels(
            width / 2,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            terrain_pixel.as_mut_ptr().cast(),
        );
    }
    if terrain_draw.draws.draw_calls == 0
        || terrain_stats.loaded_chunks != 4
        || terrain_stats.visible_terrain_instances == 0
        || terrain_pixel[..3] == [0; 3]
    {
        return Err(format!(
            "Runtime terrain world smoke failed: {terrain_stats:?}, {terrain_pixel:?}"
        ));
    }
    println!("Runtime streamed terrain world smoke passed");
    // Draw a transparent foreground over the same terrain through the ordered path.
    let glass = terrain_scene.add_asset(MeshAsset::new(
        "Smoke mixed surfaces".into(),
        Mesh::new(
            vec![
                [-0.9, 0.4, -0.6],
                [-0.5, 0.4, -0.6],
                [-0.7, 0.9, -0.6],
                [-0.8, -0.8, -0.5],
                [0.8, -0.8, -0.5],
                [0., 0.8, -0.5],
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        )?
        .with_materials(
            vec![
                Material::default(),
                Material {
                    base_color: [1., 0., 0., 0.5],
                    emissive: [1., 0., 0.],
                    ..Default::default()
                },
            ],
            vec![0, 1],
        )?
        .with_textures(
            vec![[0., 0.]; 6],
            vec![
                Texture::new(4, 4, [255, 255, 255, 255].repeat(16))?,
                Texture::new(2, 2, [255, 255, 255, 255].repeat(4))?,
            ],
            vec![None, None],
        )?
        .with_surface_textures(vec![
            SurfaceTextures {
                emissive: Some(1),
                ..Default::default()
            },
            SurfaceTextures {
                emissive: Some(0),
                ..Default::default()
            },
        ])?,
    )?)?;
    terrain_scene.objects.push(SceneObject {
        id: 2,
        parent: None,
        mesh: Some(glass),
        name: "Glass".into(),
        transform: Transform::default(),
        material: None,
    });
    let state_api = GlSceneStateApi {
        is_enabled: crate::native::glIsEnabled,
        enable: crate::native::glEnable,
        disable: crate::native::glDisable,
        get_integer_v: crate::native::glGetIntegerv,
        get_boolean_v: crate::native::glGetBooleanv,
        depth_mask: crate::native::glDepthMask,
        blend_func_separate: gl!(
            "glBlendFuncSeparate",
            unsafe extern "system" fn(u32, u32, u32, u32)
        ),
        blend_equation_separate: gl!(
            "glBlendEquationSeparate",
            unsafe extern "system" fn(u32, u32)
        ),
        get_error: crate::native::glGetError,
    };
    let read_pass_state = || {
        let mut values = [0_i32; 9];
        unsafe {
            values[0] = i32::from(crate::native::glIsEnabled(0x0b71));
            values[1] = i32::from(crate::native::glIsEnabled(0x0be2));
            let mut depth_write = 0;
            crate::native::glGetBooleanv(0x0b72, &mut depth_write);
            values[2] = i32::from(depth_write);
            for (slot, key) in values[3..]
                .iter_mut()
                .zip([0x80c9, 0x80c8, 0x80cb, 0x80ca, 0x8009, 0x883d])
            {
                crate::native::glGetIntegerv(key, slot);
            }
        }
        values
    };
    let original_pass_state = read_pass_state();
    let mut state = unsafe { GlSceneState::capture(state_api)? };
    target.begin()?;
    state.apply(gana_runtime::GlScenePass::Opaque)?;
    unsafe {
        let clear: unsafe extern "system" fn(u32, i32, *const f32) = load(b"glClearBufferfv\0")?;
        clear(0x1800, 0, [0.0_f32; 4].as_ptr());
        crate::native::glClear(0x00000100);
    }
    let ((opaque, transparent), _) = renderer.render_world_ordered(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        &mut textures,
        &material_program,
        |pass| state.apply(pass),
    )?;
    drop(state);
    if read_pass_state() != original_pass_state {
        return Err("Ordered world rendering did not restore blend and depth state".into());
    }
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut ordered_pixel = [0u8; 4];
    unsafe {
        glReadPixels(
            width / 2,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            ordered_pixel.as_mut_ptr().cast(),
        );
    }
    if opaque.draws.draw_calls <= terrain_draw.draws.draw_calls
        || transparent.draws.draw_calls != 1
        || ordered_pixel == terrain_pixel
    {
        return Err(format!(
            "Ordered world smoke failed: {terrain_pixel:?} -> {ordered_pixel:?}"
        ));
    }
    // A failed pass must still request restoration before returning the error.
    target.begin()?;
    let original_pass_state = read_pass_state();
    let mut state = unsafe { GlSceneState::capture(state_api)? };
    let mut restored = false;
    let failure = renderer.render_world_ordered(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        &mut textures,
        &material_program,
        |pass| {
            state.apply(pass)?;
            if pass == gana_runtime::GlScenePass::Restore {
                restored = true;
            }
            if pass == gana_runtime::GlScenePass::Transparent {
                return Err("Injected pass failure".into());
            }
            Ok(())
        },
    );
    let restored_before_drop = read_pass_state() == original_pass_state;
    drop(state);
    target.end([width as u32, height as u32])?;
    if !restored
        || !restored_before_drop
        || !matches!(failure, Err(ref e) if e == "Injected pass failure")
    {
        return Err("Ordered world failure did not restore the caller state".into());
    }
    // The integrated world path must match the full-texture world frame.
    target.begin()?;
    let mut state = unsafe { GlSceneState::capture(state_api)? };
    state.apply(gana_runtime::GlScenePass::Opaque)?;
    unsafe {
        let clear: unsafe extern "system" fn(u32, i32, *const f32) = load(b"glClearBufferfv\0")?;
        clear(0x1800, 0, [0.0_f32; 4].as_ptr());
        crate::native::glClear(0x00000100);
    }
    let mut world_stream = unsafe { gana_runtime::GlSurfaceMipStream::new(texture_api, 8) };
    let mut world_projection = TextureProjection::default();
    let invalid_view = renderer.render_world_ordered_projected(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        gana_runtime::GlWorldMipStreaming {
            textures: &mut world_stream,
            projection: &mut world_projection,
            sources: None,
            retention: gana_runtime::GlWorldMipRetention::Keep,
            limits: gana_runtime::GlWorldMipLimits {
                viewport: [0, height as u32],
                max_triangles: 4096,
                max_uploads: 64,
                max_upload_bytes: 1024 * 1024,
            },
        },
        &material_program,
        |_| Err("Unexpected render state change".into()),
    );
    if !matches!(invalid_view, Err(ref error) if error == "World texture projection requires a nonzero viewport")
    {
        return Err("Invalid world viewport was not rejected before rendering".into());
    }
    let failed_calls = std::cell::Cell::new(0);
    let mut failed_source = |_: gana_runtime::SurfaceTextureKey, image: &Texture| {
        failed_calls.set(failed_calls.get() + 1);
        if failed_calls.get() == 2 {
            Err("Injected world source failure".to_string())
        } else {
            Ok(std::sync::Arc::new(image.clone())
                as std::sync::Arc<dyn gana_core::TextureMipSource>)
        }
    };
    let source_failure = renderer.render_world_ordered_projected(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        gana_runtime::GlWorldMipStreaming {
            textures: &mut world_stream,
            projection: &mut world_projection,
            sources: Some(&mut failed_source),
            retention: gana_runtime::GlWorldMipRetention::Keep,
            limits: gana_runtime::GlWorldMipLimits {
                viewport: [width as u32, height as u32],
                max_triangles: 4096,
                max_uploads: 64,
                max_upload_bytes: 1024 * 1024,
            },
        },
        &material_program,
        |_| Err("Unexpected render state change".into()),
    );
    if !matches!(source_failure, Err(ref error) if error == "Injected world source failure")
        || failed_calls.get() != 2
    {
        return Err("World source failure was not propagated before rendering".into());
    }
    let source_calls = std::cell::Cell::new(0);
    let mut resolve_source = |_: gana_runtime::SurfaceTextureKey, image: &Texture| {
        source_calls.set(source_calls.get() + 1);
        Ok(std::sync::Arc::new(image.clone()) as std::sync::Arc<dyn gana_core::TextureMipSource>)
    };
    // Seed an unrelated texture while the first world upload is pending.
    let unrelated_mesh = &scene.assets[0].mesh;
    let unrelated_surface = gana_runtime::resolve_render_surface(unrelated_mesh, Some(0), None);
    world_stream.register(unrelated_mesh, unrelated_surface)?;
    let deferred = renderer.render_world_ordered_projected(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        gana_runtime::GlWorldMipStreaming {
            textures: &mut world_stream,
            projection: &mut world_projection,
            sources: Some(&mut resolve_source),
            retention: gana_runtime::GlWorldMipRetention::VisibleExclusive,
            limits: gana_runtime::GlWorldMipLimits {
                viewport: [width as u32, height as u32],
                max_triangles: 4096,
                max_uploads: 0,
                max_upload_bytes: 1024 * 1024,
            },
        },
        &material_program,
        |_| Err("Unexpected render state change".into()),
    );
    if !matches!(deferred, Err(ref error) if error.starts_with("World mip uploads are not ready")) {
        return Err("Incomplete mip uploads were not deferred before drawing".into());
    }
    let ((world_opaque, world_transparent), _, uploads) = renderer.render_world_ordered_projected(
        &terrain_scene,
        &mut terrain,
        gana_runtime::GlOrderedWorldView {
            terrain: terrain_view,
            forward: [0., 0., 1.],
            material: &terrain_frame,
        },
        gana_runtime::GlWorldMipStreaming {
            textures: &mut world_stream,
            projection: &mut world_projection,
            sources: Some(&mut resolve_source),
            retention: gana_runtime::GlWorldMipRetention::VisibleExclusive,
            limits: gana_runtime::GlWorldMipLimits {
                viewport: [width as u32, height as u32],
                max_triangles: 4096,
                max_uploads: 64,
                max_upload_bytes: 1024 * 1024,
            },
        },
        &material_program,
        |pass| state.apply(pass),
    )?;
    drop(state);
    target.end([width as u32, height as u32])?;
    mapper.composite(target, tone, true)?;
    unsafe { glFinish() };
    let mut world_pixel = [0u8; 4];
    unsafe {
        glReadPixels(
            width / 2,
            height / 2,
            1,
            1,
            0x1908,
            0x1401,
            world_pixel.as_mut_ptr().cast(),
        );
    }
    if world_opaque.draws.draw_calls == 0
        || world_transparent.draws.draw_calls == 0
        || uploads.uploads < 2
        || uploads.released_textures != 1
        || source_calls.get() != 1
        || world_pixel != ordered_pixel
    {
        return Err(format!(
            "Projected world mismatch: {ordered_pixel:?} vs {world_pixel:?}, {uploads:?}"
        ));
    }
    if world_stream
        .flush_pending_budgeted(64, 1024 * 1024)?
        .uploads
        != 0
    {
        return Err("Flushing pending uploads unexpectedly generated new mips".into());
    }
    let demand = world_stream.demand();
    if demand.requested == 0 || demand.requested != demand.resident + demand.waiting + demand.failed
    {
        return Err(format!("Invalid world mip demand counters: {demand:?}"));
    }
    let mut retention_batcher = gana_runtime::RenderBatcher::default();
    let retained_world = terrain.prepare_world_ordered(
        &mut retention_batcher,
        &terrain_scene,
        terrain_view,
        [0., 0., 1.],
    )?;
    world_stream.set_budget(12)?;
    world_stream.register(unrelated_mesh, unrelated_surface)?;
    if world_stream
        .retain_ordered(&retained_world.scene, &retained_world.passes)
        .is_ok()
    {
        return Err("World texture retention accepted pending uploads".into());
    }
    world_stream.update(64)?;
    let invalid_plan = gana_runtime::RenderPassPlan {
        opaque: vec![gana_runtime::RenderBatch {
            mesh: u64::MAX,
            material: None,
            mirrored: false,
            instances: Vec::new(),
        }],
        transparent: Vec::new(),
    };
    if world_stream
        .retain_ordered(&retained_world.scene, &invalid_plan)
        .is_ok()
    {
        return Err("World texture retention accepted a missing mesh".into());
    }
    let removed = world_stream.retain_ordered(&retained_world.scene, &retained_world.passes)?;
    if removed != 1
        || world_stream.retain_ordered(&retained_world.scene, &retained_world.passes)? != 0
    {
        return Err(format!(
            "World texture retention removed {removed} unrelated textures"
        ));
    }
    world_stream.validate_ordered_projected(
        &retained_world.scene,
        &retained_world.passes,
        &world_projection,
    )?;
    drop(world_stream);
    // Compare ordered full, streamed and projected textures on the same mesh.
    let ordered_batches: Vec<_> = batches
        .iter()
        .flat_map(|batch| {
            batch
                .instances
                .iter()
                .map(move |instance| gana_runtime::RenderBatch {
                    mesh: batch.mesh,
                    material: if instance.object == 1 {
                        Some(Material {
                            base_color: [1., 1., 1., 0.5],
                            emissive: [1., 1., 1.],
                            ..Default::default()
                        })
                    } else {
                        batch.material
                    },
                    mirrored: batch.mirrored,
                    instances: vec![*instance],
                })
        })
        .collect();
    let plan = gana_runtime::plan_render_passes(&scene, ordered_batches, frame.eye, [0., 0., 1.])?;
    let mut ordered_projection = TextureProjection::default();
    ordered_projection.update_ordered_detailed(
        &scene,
        &plan,
        frame.view_projection,
        [width as u32, height as u32],
        32,
    )?;
    coordinated.prepare_ordered_projected(&scene, &plan, &ordered_projection)?;
    coordinated.update(16)?;
    let mut reference = None;
    for mode in 0..3 {
        target.begin()?;
        let mut state = unsafe { GlSceneState::capture(state_api)? };
        state.apply(gana_runtime::GlScenePass::Opaque)?;
        unsafe {
            let clear: unsafe extern "system" fn(u32, i32, *const f32) =
                load(b"glClearBufferfv\0")?;
            clear(0x1800, 0, [0.0_f32; 4].as_ptr());
            crate::native::glClear(0x00000100);
        }
        let mut projected_pixels = |_: &Mesh, _: gana_runtime::RenderSurface| [4., 4.];
        let (opaque, transparent) = match mode {
            0 => renderer.render_ordered(
                &scene,
                &plan,
                &mut textures,
                &material_program,
                &frame,
                |pass| state.apply(pass),
            )?,
            1 => renderer.render_ordered_streamed(
                &scene,
                &plan,
                &mut GlStreamedSurfaceBindings {
                    device: &streamed_gpu,
                    stream: &stream,
                    projected_pixels: &mut projected_pixels,
                },
                &material_program,
                &frame,
                |pass| state.apply(pass),
            )?,
            _ => renderer.render_ordered_projected(
                &scene,
                &plan,
                gana_runtime::GlProjectedSurfaceBindings {
                    textures: &coordinated,
                    projection: &ordered_projection,
                },
                &material_program,
                &frame,
                |pass| state.apply(pass),
            )?,
        };
        drop(state);
        target.end([width as u32, height as u32])?;
        mapper.composite(target, tone, true)?;
        unsafe { glFinish() };
        let mut pixels = [[0u8; 4]; 2];
        for (pixel, x) in pixels.iter_mut().zip([width * 3 / 10, width * 7 / 10]) {
            unsafe {
                glReadPixels(
                    x,
                    height / 2,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    pixel.as_mut_ptr().cast(),
                );
            }
        }
        if opaque.draws.draw_calls == 0
            || transparent.draws.draw_calls == 0
            || reference.is_some_and(|expected| expected != pixels)
        {
            return Err(format!(
                "Ordered mip rendering differs in mode {mode}: {pixels:?}"
            ));
        }
        reference = Some(pixels);
    }
    // Both ordered passes must share the retained mesh set across frames.
    let mut retention_scene = scene.clone();
    let transparent_asset = terrain_scene
        .asset(glass)
        .ok_or("Missing smoke glass")?
        .clone();
    retention_scene.add_asset(transparent_asset)?;
    let instance = batches[0].instances[0];
    let retention_plan = gana_runtime::RenderPassPlan {
        opaque: vec![gana_runtime::RenderBatch {
            mesh: batches[0].mesh,
            material: None,
            mirrored: false,
            instances: vec![instance],
        }],
        transparent: vec![gana_runtime::RenderBatch {
            mesh: glass,
            material: Some(Material {
                base_color: [1., 1., 1., 0.5],
                ..Default::default()
            }),
            mirrored: false,
            instances: vec![instance],
        }],
    };
    let mesh_bytes = |mesh: &Mesh| -> Result<usize, String> {
        let data = gana_runtime::MeshDrawData::from_mesh(mesh)?;
        Ok(std::mem::size_of_val(data.vertices()) + std::mem::size_of_val(data.indices()))
    };
    let opaque_bytes = mesh_bytes(
        &retention_scene
            .asset(batches[0].mesh)
            .ok_or("Missing opaque mesh")?
            .mesh,
    )?;
    let glass_bytes = mesh_bytes(
        &retention_scene
            .asset(glass)
            .ok_or("Missing transparent mesh")?
            .mesh,
    )?;
    let mut limited_renderer = unsafe {
        GlSceneRenderer::new(
            buffer_api,
            draw_api,
            opaque_bytes.max(glass_bytes),
            1024 * 1024,
        )?
    };
    let mut state_changed = false;
    let budget_error = limited_renderer.render_ordered(
        &retention_scene,
        &retention_plan,
        &mut textures,
        &material_program,
        &frame,
        |_| {
            state_changed = true;
            Ok(())
        },
    );
    if state_changed
        || !matches!(budget_error, Err(ref error) if error == "Mesh device budget exceeded")
        || limited_renderer.memory().resident_meshes != 1
    {
        return Err("Ordered mesh budget failure occurred after rendering began".into());
    }
    if limited_renderer.set_mesh_budget(0).is_ok() {
        return Err("Mesh budget accepted less than current residency".into());
    }
    limited_renderer.set_mesh_budget(
        opaque_bytes
            .checked_add(glass_bytes)
            .ok_or("Mesh budget overflow")?,
    )?;
    target.begin()?;
    let mut retry_state = unsafe { GlSceneState::capture(state_api)? };
    let (retry_opaque, retry_transparent) = limited_renderer.render_ordered(
        &retention_scene,
        &retention_plan,
        &mut textures,
        &material_program,
        &frame,
        |pass| retry_state.apply(pass),
    )?;
    drop(retry_state);
    target.end([width as u32, height as u32])?;
    if retry_opaque.meshes.uploaded + retry_transparent.meshes.uploaded != 1
        || retry_opaque.meshes.reused + retry_transparent.meshes.reused != 1
    {
        return Err("Ordered mesh retry did not reuse the successful upload".into());
    }
    if limited_renderer.retain_meshes([batches[0].mesh.min(glass)]) != 1 {
        return Err("Explicit mesh retention did not release one buffer".into());
    }
    limited_renderer.set_mesh_budget(opaque_bytes.max(glass_bytes))?;
    limited_renderer.release()?;
    renderer.set_mesh_retention(gana_runtime::GlSceneMeshRetention::VisibleBatches);
    for iteration in 0..2 {
        target.begin()?;
        let mut state = unsafe { GlSceneState::capture(state_api)? };
        let (opaque, transparent) = renderer.render_ordered(
            &retention_scene,
            &retention_plan,
            &mut textures,
            &material_program,
            &frame,
            |pass| state.apply(pass),
        )?;
        drop(state);
        target.end([width as u32, height as u32])?;
        if transparent.memory.resident_meshes != 2
            || opaque.draws.draw_calls == 0
            || transparent.draws.draw_calls == 0
            || (iteration == 0 && transparent.meshes.uploaded != 1)
            || (iteration == 1 && (opaque.meshes.uploaded != 0 || transparent.meshes.uploaded != 0))
        {
            return Err(format!(
                "Visible mesh retention failed on frame {iteration}: {opaque:?}, {transparent:?}"
            ));
        }
    }
    drop(streamed_gpu);
    println!("Runtime ordered terrain, transparency and streamed mip smoke passed");
    drop(coordinated);
    renderer.release()?;
    if renderer.memory().mesh_bytes != 0
        || renderer.memory().instance_bytes != 0
        || renderer.memory().resident_meshes != 0
    {
        return Err("Runtime scene renderer did not release its GPU resources".into());
    }
    let removed_textures = textures.retain_scene(&Scene::default())?;
    if removed_textures != 4 || textures.bytes() != 0 || !textures.is_empty() {
        return Err(format!(
            "Runtime scene texture cache did not release unused images: removed {removed_textures}, bytes {}, entries {}",
            textures.bytes(),
            textures.len()
        ));
    }
    println!(
        "Runtime indexed scene batch -> HDR -> tone-map -- culling {culling:?}, left {left_pixel:?}, right {right_pixel:?}, retained {retained_textures} live textures, repeated cache frame {cached:?}, released {removed_textures} unused textures"
    );
    Ok((left_pixel, right_pixel))
}

fn expected_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Verify material texture filtering on the current GL context.
unsafe fn anisotropy_smoke(target: &mut GlHdrTarget, api: GlMaterialApi) -> Result<(), String> {
    use crate::native::*;
    #[link(name = "opengl32")]
    unsafe extern "system" {
        fn glGetTexParameteriv(target: u32, name: u32, value: *mut i32);
    }
    let active: unsafe extern "system" fn(u32) = unsafe { load(b"glActiveTexture\0")? };
    let mut old_unit = 0;
    unsafe {
        glGetIntegerv(0x84e0, &mut old_unit);
        active(0x84c0);
    }
    let mut old_binding = 0;
    unsafe {
        glGetIntegerv(0x8069, &mut old_binding);
    }
    let result = (|| {
        let image = Texture::new(2, 2, [75, 120, 160, 255].repeat(4))?;
        let key = gana_runtime::SurfaceTextureKey {
            content: image.content_id(),
            usage: gana_core::TextureUsage::Color,
        };
        let (_, _, texture_api) = unsafe { draw_apis()? };
        let mut filtered = unsafe { GlTextureDevice::new(texture_api, 1024 * 1024) };
        let mut isotropic =
            unsafe { GlTextureDevice::new_with_anisotropy(texture_api, 1024 * 1024, 1) };
        filtered.ensure(key, &image)?;
        isotropic.ensure(key, &image)?;
        let supported = filtered
            .anisotropy_supported()
            .ok_or("Missing anisotropy probe")?;
        if supported {
            let editor = crate::render::texture_resource_id(&image, gana_core::TextureUsage::Color)
                .ok_or("Editor anisotropy texture upload failed")?;
            for (name, expected) in [
                (filtered.name(key).unwrap(), 8),
                (isotropic.name(key).unwrap(), 1),
                (editor, 8),
            ] {
                let mut value = 0;
                unsafe {
                    glBindTexture(0x0de1, name);
                    glGetTexParameteriv(0x0de1, 0x84fe, &mut value);
                }
                if value < 1 || value > expected || (expected > 1 && value == 1) {
                    return Err(format!(
                        "Anisotropy mismatch: requested {expected}, got {value}"
                    ));
                }
            }
            // A grazing footprint spans eight texels horizontally and one
            // vertically. Horizontal stripes reveal isotropic mip blur.
            let pixels: Vec<_> = (0..64)
                .flat_map(|y| {
                    (0..64).flat_map(move |_| {
                        let c = if (y / 2) % 2 == 0 { 255 } else { 0 };
                        [c, c, c, 255]
                    })
                })
                .collect();
            let stripes = Texture::new(64, 64, pixels)?;
            let stripe_key = gana_runtime::SurfaceTextureKey {
                content: stripes.content_id(),
                ..key
            };
            filtered.ensure(stripe_key, &stripes)?;
            isotropic.ensure(stripe_key, &stripes)?;
            let sources: [(u32, &[u8]); 2] = [
                (0x8b31, b"#version 330 compatibility\nvoid main() { gl_Position = gl_Vertex; gl_TexCoord[0] = gl_MultiTexCoord0; }\0"),
                (0x8b30, b"#version 330 compatibility\nuniform sampler2D image; void main() { gl_FragColor = texture(image, gl_TexCoord[0].xy); }\0"),
            ];
            let mut shaders = [0; 2];
            let mut compiled = true;
            for (i, (kind, source)) in sources.into_iter().enumerate() {
                shaders[i] = unsafe { (api.create_shader)(kind) };
                let ptr = source.as_ptr();
                let mut status = 0;
                unsafe {
                    (api.shader_source)(shaders[i], 1, &ptr, std::ptr::null());
                    (api.compile_shader)(shaders[i]);
                    (api.shader_iv)(shaders[i], 0x8b81, &mut status);
                }
                compiled &= status != 0;
            }
            let program = unsafe { (api.create_program)() };
            let mut linked = 0;
            unsafe {
                for shader in shaders {
                    (api.attach_shader)(program, shader);
                }
                (api.link_program)(program);
                (api.program_iv)(program, 0x8b82, &mut linked);
                for shader in shaders {
                    (api.delete_shader)(shader);
                }
            }
            if !compiled || linked == 0 {
                unsafe {
                    (api.delete_program)(program);
                }
                return Err("Anisotropy test shader failed".into());
            }
            target.resize(64, 64)?;
            unsafe {
                (api.use_program)(program);
                glMatrixMode(0x1701);
                glPushMatrix();
                glLoadIdentity();
                glMatrixMode(0x1700);
                glPushMatrix();
                glLoadIdentity();
                glDisable(0x0b71);
                glDisable(0x0be2);
                glDisable(0x0b44);
                glDisable(0x0b50);
                glDisable(0x0b60);
                glDisable(0x0bc0);
                glEnable(0x0de1);
                glColor4f(1., 1., 1., 1.);
            }
            let mut contrast = [0_f32; 2];
            for (i, name) in [
                isotropic.name(stripe_key).unwrap(),
                filtered.name(stripe_key).unwrap(),
            ]
            .into_iter()
            .enumerate()
            {
                target.begin()?;
                let mut pixels = [0_f32; 64 * 64 * 4];
                unsafe {
                    glBindTexture(0x0de1, name);
                    glBegin(0x0007);
                    for (x, y, u, v) in [
                        (-1., -1., 0., 0.),
                        (1., -1., 8., 0.),
                        (1., 1., 8., 1.),
                        (-1., 1., 0., 1.),
                    ] {
                        glTexCoord2f(u, v);
                        glVertex3f(x, y, 0.);
                    }
                    glEnd();
                    glReadPixels(0, 0, 64, 64, 0x1908, 0x1406, pixels.as_mut_ptr().cast());
                }
                target.end([64, 64])?;
                let values: Vec<_> = pixels.iter().step_by(4).copied().collect();
                let mean = values.iter().sum::<f32>() / values.len() as f32;
                contrast[i] = (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>()
                    / values.len() as f32)
                    .sqrt();
            }
            unsafe {
                (api.use_program)(0);
                (api.delete_program)(program);
                glDisable(0x0de1);
                glMatrixMode(0x1700);
                glPopMatrix();
                glMatrixMode(0x1701);
                glPopMatrix();
                glMatrixMode(0x1700);
                glEnable(0x0b71);
            }
            if contrast.iter().any(|v| !v.is_finite()) || contrast[1] < 0.01 {
                return Err(format!("Invalid anisotropic stripe readback: {contrast:?}"));
            }
            println!("Grazing texture contrast, isotropic and anisotropic: {contrast:?}");
        }
        println!("Material anisotropy GPU check passed, supported {supported}");
        Ok(())
    })();
    unsafe {
        glBindTexture(0x0de1, old_binding as u32);
        active(old_unit as u32);
    }
    result
}

/// Read back a grazing virtual texture with deliberately shuffled atlas pages.
unsafe fn virtual_anisotropy_smoke(
    target: &mut GlHdrTarget,
    api: GlMaterialApi,
) -> Result<(), String> {
    use crate::native::*;
    #[link(name = "opengl32")]
    unsafe extern "system" {
        fn glGenTextures(count: i32, names: *mut u32);
        fn glDeleteTextures(count: i32, names: *const u32);
        fn glTexImage2D(
            target: u32,
            level: i32,
            internal: i32,
            width: i32,
            height: i32,
            border: i32,
            format: u32,
            kind: u32,
            pixels: *const c_void,
        );
        fn glTexParameteri(target: u32, name: u32, value: i32);
        fn glGetIntegerv(name: u32, value: *mut i32);
    }
    let active: unsafe extern "system" fn(u32) =
        gl!("glActiveTexture", unsafe extern "system" fn(u32));
    let vertex = "#version 330 compatibility\nvoid main() { gl_Position = gl_Vertex; gl_TexCoord[0] = gl_MultiTexCoord0; }";
    let fragment = format!(
        "#version 330 compatibility\nuniform sampler2D atlas;\nuniform sampler2D pages;\n{}\nvoid main() {{ gl_FragColor = virtual_sample(gl_TexCoord[0].xy, atlas, pages, vec3(64,64,32), vec3(0,2,0)); }}",
        include_str!("../../gana_runtime/shaders/virtual_sampling.glsl")
    );
    let sources = [vertex, fragment.as_str()];
    let mut shaders = [0; 2];
    let mut compiled = true;
    for (i, source) in sources.into_iter().enumerate() {
        let source = std::ffi::CString::new(source).map_err(|e| e.to_string())?;
        let ptr = source.as_ptr().cast::<u8>();
        let mut status = 0;
        unsafe {
            shaders[i] = (api.create_shader)([0x8b31, 0x8b30][i]);
            (api.shader_source)(shaders[i], 1, &ptr, std::ptr::null());
            (api.compile_shader)(shaders[i]);
            (api.shader_iv)(shaders[i], 0x8b81, &mut status);
        }
        compiled &= status != 0;
    }
    let program = unsafe { (api.create_program)() };
    let mut linked = 0;
    unsafe {
        for shader in shaders {
            (api.attach_shader)(program, shader);
        }
        (api.link_program)(program);
        (api.program_iv)(program, 0x8b82, &mut linked);
        for shader in shaders {
            (api.delete_shader)(shader);
        }
    }
    if !compiled || linked == 0 {
        unsafe { (api.delete_program)(program) };
        return Err("Virtual anisotropy shader failed to compile or link".into());
    }
    let mut names = [0; 2];
    let mut old_active = 0;
    let mut old_bindings = [0; 2];
    unsafe {
        glGetIntegerv(0x84e0, &mut old_active);
        for (unit, binding) in old_bindings.iter_mut().enumerate() {
            active(0x84c0 + unit as u32);
            glGetIntegerv(0x8069, binding);
        }
        glGenTextures(2, names.as_mut_ptr());
    }
    let result = (|| {
        // Reverse the page order to ensure neighboring virtual texels can
        // reside in unrelated atlas slots.
        let mut atlas = vec![0u8; 64 * 64 * 4];
        let mut table = Vec::new();
        for py in 0..2usize {
            for px in 0..2usize {
                let slot = 3 - (py * 2 + px);
                table.extend_from_slice(&[slot as u8, 0, 0, 255]);
                for y in 0..32 {
                    for x in 0..32 {
                        let value = if ((py * 32 + y) / 2) % 2 == 0 { 255 } else { 0 };
                        let index = ((slot / 2 * 32 + y) * 64 + slot % 2 * 32 + x) * 4;
                        atlas[index..index + 4].copy_from_slice(&[value, value, value, 255]);
                    }
                }
            }
        }
        target.resize(64, 64)?;
        unsafe {
            for (unit, (size, data)) in [(64, &atlas), (2, &table)].into_iter().enumerate() {
                active(0x84c0 + unit as u32);
                glBindTexture(0x0de1, names[unit]);
                glTexImage2D(
                    0x0de1,
                    0,
                    0x8058,
                    size,
                    size,
                    0,
                    0x1908,
                    0x1401,
                    data.as_ptr().cast(),
                );
                glTexParameteri(0x0de1, 0x2801, 0x2600);
                glTexParameteri(0x0de1, 0x2800, 0x2600);
            }
            (api.use_program)(program);
            (api.uniform_1i)((api.uniform_location)(program, c"atlas".as_ptr().cast()), 0);
            (api.uniform_1i)((api.uniform_location)(program, c"pages".as_ptr().cast()), 1);
            glDisable(0x0b71);
            glDisable(0x0be2);
            glDisable(0x0b44);
            glDisable(0x0c11);
        }
        target.begin()?;
        let mut pixels = [0f32; 64 * 64 * 4];
        unsafe {
            glBegin(0x0007);
            for (x, y, u, v) in [
                (-1., -1., 0.0078125, 0.),
                (1., -1., 8.0078125, 0.),
                (1., 1., 8.0078125, 1.),
                (-1., 1., 0.0078125, 1.),
            ] {
                glTexCoord2f(u, v);
                glVertex3f(x, y, 0.);
            }
            glEnd();
            glReadPixels(0, 0, 64, 64, 0x1908, 0x1406, pixels.as_mut_ptr().cast());
        }
        target.end([64, 64])?;
        let error: f32 = (0..64 * 64)
            .map(|i| {
                let expected = if (i / 64 / 2) % 2 == 0 { 1. } else { 0. };
                (pixels[i * 4] - expected).abs()
            })
            .sum::<f32>()
            / (64 * 64) as f32;
        if !error.is_finite() || error > 0.05 || unsafe { glGetError() } != 0 {
            return Err(format!("Virtual grazing texture readback error {error}"));
        }
        println!("Virtual grazing texture shuffled-page mean error: {error}");
        Ok(())
    })();
    unsafe {
        (api.use_program)(0);
        (api.delete_program)(program);
        for (unit, binding) in old_bindings.into_iter().enumerate() {
            active(0x84c0 + unit as u32);
            glBindTexture(0x0de1, binding as u32);
        }
        active(old_active as u32);
        glDeleteTextures(2, names.as_ptr());
        glEnable(0x0b71);
    }
    result
}

/// Exercise the editor's ordinary and instanced alpha-tested shadow draws.
unsafe fn editor_shadow_cutout_smoke(
    target: &mut GlHdrTarget,
    material_api: GlMaterialApi,
) -> Result<(), String> {
    use crate::{instancing, mesh_buffer, native::*, normal_preview, render};
    use gana_core::Affine;

    const WIDTH: i32 = 32;
    const HEIGHT: i32 = 16;
    target.resize(WIDTH as u32, HEIGHT as u32)?;
    let image = Texture::new(2, 1, vec![255, 255, 255, 0, 255, 255, 255, 255])?;
    let mesh = Mesh::new(
        vec![
            [-0.9, -0.9, 0.],
            [0.9, -0.9, 0.],
            [0.9, 0.9, 0.],
            [-0.9, 0.9, 0.],
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )?
    .with_materials(vec![Material::default()], vec![0, 0])?
    .with_textures(
        vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
        vec![image],
        vec![Some(0)],
    )?;
    let asset = MeshAsset::new("Shadow cutout".into(), mesh)?;
    let mixed = Mesh::new(
        vec![
            [-0.9, -0.9, 0.],
            [0., -0.9, 0.],
            [0., 0.9, 0.],
            [-0.9, 0.9, 0.],
            [0., -0.9, 0.],
            [0.9, -0.9, 0.],
            [0.9, 0.9, 0.],
            [0., 0.9, 0.],
        ],
        vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
    )?
    .with_materials(
        vec![
            Material::default(),
            Material {
                base_color: [1., 1., 1., 0.5],
                ..Default::default()
            },
        ],
        vec![0, 0, 1, 1],
    )?;
    let mixed = MeshAsset::new("Mixed shadow materials".into(), mixed)?;
    let (buffers, runs) =
        mesh_buffer::prepare(asset.id, &asset.mesh).ok_or("Shadow cutout mesh upload failed")?;
    let worlds = [-0.5, 0.5].map(|x| {
        Affine::from_transform(&Transform {
            position: [x, 0., 0.],
            scale: [0.5, 1., 1.],
            ..Default::default()
        })
    });
    let instances = instancing::upload((asset.id, None, usize::MAX, true), &worlds)
        .ok_or("Shadow cutout instance upload failed")?;
    unsafe {
        glMatrixMode(0x1701);
        glPushMatrix();
        glLoadIdentity();
        glMatrixMode(0x1700);
        glPushMatrix();
        glLoadIdentity();
        for state in [0x0b71, 0x0b44, 0x0be2, 0x0c11, 0x0b90] {
            glDisable(state);
        }
        glColorMask(1, 1, 1, 1);
    }
    let result = (|| {
        let mut samples = [[0u8; 4]; 4];
        for (case, (instanced, opacity)) in [(false, 1.), (true, 1.), (false, 0.5), (true, 0.5)]
            .into_iter()
            .enumerate()
        {
            target.begin()?;
            unsafe {
                glClearColor(0., 0., 0., 0.);
                glClear(0x4000 | 0x0100);
            }
            let material = Some(Material {
                base_color: [1., 1., 1., opacity],
                ..Default::default()
            });
            if instanced {
                for &run in runs.iter() {
                    if !render::shadow_depth_material(&asset, material, run.slot, true, false) {
                        return Err("Instanced shadow depth shader unavailable".into());
                    }
                    instancing::draw_shadow(buffers, instances, run, worlds.len());
                }
                normal_preview::disable();
            } else {
                for world in worlds {
                    unsafe {
                        glPushMatrix();
                        glMultMatrixf(world.matrix().as_ptr());
                    }
                    render::shadow_depth_mesh(&asset, material, false);
                    unsafe {
                        glPopMatrix();
                    }
                }
            }
            for (i, x) in [4, 12, 20, 28].into_iter().enumerate() {
                let mut rgba = [0u8; 4];
                unsafe {
                    glReadPixels(x, 8, 1, 1, 0x1908, 0x1401, rgba.as_mut_ptr().cast());
                }
                samples[case][i] = rgba[0];
            }
            target.end([WIDTH as u32, HEIGHT as u32])?;
        }
        if samples[0] != samples[1]
            || samples[2] != samples[3]
            || samples[0] != [0, 255, 0, 255]
            || samples[2] != [0; 4]
        {
            return Err(format!("Editor shadow cutout mismatch: {samples:?}"));
        }
        target.begin()?;
        unsafe {
            glClearColor(0., 0., 0., 0.);
            glClear(0x4000 | 0x0100);
        }
        render::shadow_depth_mesh(&mixed, None, false);
        let mut mixed_samples = [[0u8; 4]; 2];
        for (i, x) in [8, 24].into_iter().enumerate() {
            unsafe {
                glReadPixels(
                    x,
                    8,
                    1,
                    1,
                    0x1908,
                    0x1401,
                    mixed_samples[i].as_mut_ptr().cast(),
                );
            }
        }
        target.end([WIDTH as u32, HEIGHT as u32])?;
        if mixed_samples[0][0] != 255 || mixed_samples[1][0] != 0 {
            return Err(format!("Mixed shadow material mismatch: {mixed_samples:?}"));
        }
        let (buffers, draws, texture_api) = unsafe { draw_apis()? };
        let depth = unsafe { GlMaterialProgram::new_depth(material_api)? };
        let mut renderer =
            unsafe { GlSceneRenderer::new(buffers, draws, 1024 * 1024, 1024 * 1024)? };
        let mut textures = unsafe { GlTextureDevice::new(texture_api, 1024 * 1024) };
        let mut scene = Scene::default();
        let id = scene.add_asset(mixed.clone())?;
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let frame = MaterialFrame::from_scene_lighting(identity, [0.; 3], scene.lighting)?;
        for (material, expected, expected_draws) in [
            (None, [0.5_f32, 1.], 1),
            (Some(Material::default()), [0.5, 0.5], 2),
            (
                Some(Material {
                    base_color: [1., 1., 1., 0.5],
                    ..Default::default()
                }),
                [1., 1.],
                0,
            ),
        ] {
            let batch = gana_runtime::RenderBatch {
                mesh: id,
                material,
                mirrored: false,
                instances: vec![gana_runtime::RenderInstance {
                    object: 1,
                    world: Affine::default(),
                }],
            };
            target.begin()?;
            unsafe {
                glEnable(0x0b71);
                glClear(0x4000 | 0x0100);
            }
            let stats = renderer.render(&scene, &[batch], &mut textures, &depth, &frame)?;
            let mut depths = [0_f32; 2];
            for (i, x) in [8, 24].into_iter().enumerate() {
                unsafe {
                    glReadPixels(
                        x,
                        8,
                        1,
                        1,
                        0x1902,
                        0x1406,
                        (&mut depths[i] as *mut f32).cast(),
                    );
                }
            }
            target.end([WIDTH as u32, HEIGHT as u32])?;
            unsafe {
                glDisable(0x0b71);
            }
            if stats.draws.draw_calls != expected_draws
                || depths
                    .iter()
                    .zip(expected)
                    .any(|(a, b)| (a - b).abs() > 0.001)
            {
                return Err(format!(
                    "Runtime shadow depth mismatch: {depths:?}, expected {expected:?}, draws {:?}",
                    stats.draws
                ));
            }
        }
        println!("Editor shadow cutouts and blended opacity verified: {samples:?}");
        Ok(())
    })();
    unsafe {
        glMatrixMode(0x1700);
        glPopMatrix();
        glMatrixMode(0x1701);
        glPopMatrix();
        glMatrixMode(0x1700);
        glEnable(0x0b71);
    }
    result
}

/// Compare shadow filtering and cascade selection in both HDR renderers.
unsafe fn editor_shadow_parity_smoke(
    target: &mut GlHdrTarget,
    material_api: GlMaterialApi,
) -> Result<(), String> {
    use crate::{native::*, normal_preview, shadows};
    use gana_core::SceneLighting;
    use gana_runtime::{DirectionalShadow, DirectionalShadowCascades};

    const SIZE: i32 = 16;
    const MAP: i32 = 32;
    target.resize(SIZE as u32, SIZE as u32)?;
    let (buffers, draws, textures) = unsafe { draw_apis()? };
    let program = unsafe { GlMaterialProgram::new(material_api)? };
    let mut renderer = unsafe { GlSceneRenderer::new(buffers, draws, 1024 * 1024, 1024 * 1024)? };
    let mut device = unsafe { GlTextureDevice::new(textures, 1024 * 1024) };
    let active_texture: unsafe extern "system" fn(u32) = unsafe { load(b"glActiveTexture\0")? };
    let vertices = [(-0.9, -0.9), (0.9, -0.9), (0.9, 0.9), (-0.9, 0.9)]
        .map(|(x, y)| [x, y, -0.5 + 0.12 * x + 0.08 * y]);
    let normal = {
        let n = [-0.12_f32, -0.08, 1.];
        let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        n.map(|v| v / length)
    };
    let mesh = Mesh::new(vertices.to_vec(), vec![[0, 1, 2], [0, 2, 3]])?
        .with_vertex_normals(vec![normal; 4])?;
    let mut scene = Scene::default();
    let id = scene.add_asset(MeshAsset::new("Shadow parity".into(), mesh)?)?;
    let material = Material {
        base_color: [0.6, 0.4, 0.2, 1.],
        emissive: [0.; 3],
        metallic: 0.,
        roughness: 1.,
    };
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(id),
        material: Some(material),
        name: "Shadow parity".into(),
        transform: Transform::default(),
    });
    let identity: [f32; 16] = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
    let texture_matrix: [f32; 16] = [
        0.5, 0., 0., 0., 0., 0.5, 0., 0., 0., 0., 0.5, 0., 0.5085, 0.5115, 0.5, 1.,
    ];
    let mut shadow_clip = identity;
    shadow_clip[12] = 0.017;
    shadow_clip[13] = 0.023;
    let light = SceneLighting {
        direction: [0., 0., 1.],
        ambient: 0.,
        intensity: 1.,
        environment: gana_core::EnvironmentLighting {
            reflection: 0.,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut maps = [0u32; 4];
    unsafe {
        active_texture(0x84c0);
        glGenTextures(4, maps.as_mut_ptr());
    }
    let pixel = |tile: usize, x: i32, y: i32| -> [u8; 4] {
        let lit = match tile {
            0 => (x / 3 + y / 4) % 2 == 0,
            1 => (x / 5 + y / 3) % 2 == 0,
            _ => (x / 4) % 3 == 0,
        };
        // Store the receiver plane at texel centers, with a deliberate
        // occluder offset in alternating regions.
        let world_x = 2. * ((x as f32 + 0.5) / MAP as f32 - 0.5085);
        let world_y = 2. * ((y as f32 + 0.5) / MAP as f32 - 0.5115);
        let depth = 0.25 + 0.06 * world_x + 0.04 * world_y;
        let d = ((depth - if lit { 0.0 } else { 0.06 }) * 255.).round() as u8;
        [d, d, d, 255]
    };
    for (index, &map) in maps.iter().enumerate() {
        let width = if index == 3 { MAP * 3 } else { MAP };
        let mut data = Vec::new();
        for y in 0..MAP {
            for x in 0..width {
                let tile = if index == 3 {
                    (x / MAP) as usize
                } else {
                    index
                };
                data.extend_from_slice(&pixel(tile, x % MAP, y));
            }
        }
        unsafe {
            glBindTexture(0x0de1, map);
            glTexImage2D(
                0x0de1,
                0,
                0x8058,
                width,
                MAP,
                0,
                0x1908,
                0x1401,
                data.as_ptr().cast(),
            );
            for param in [0x2800, 0x2801] {
                glTexParameteri(0x0de1, param, 0x2600);
            }
            for param in [0x2802, 0x2803] {
                glTexParameteri(0x0de1, param, 0x812f);
            }
        }
    }
    normal_preview::set_reflection_probe(
        None,
        crate::math::Camera {
            position: crate::math::V3(0., 0., 0.),
            yaw: std::f32::consts::PI,
            pitch: 0.,
            roll: 0.,
            ..Default::default()
        },
    );
    normal_preview::set_view_up([0., 1., 0.], 0.);
    normal_preview::set_point_lights(&[], identity);
    normal_preview::set_spot_lights(&[], identity);
    normal_preview::set_surface_wetness(0.);
    unsafe {
        glMatrixMode(0x1701);
        glPushMatrix();
        glLoadIdentity();
        glMatrixMode(0x1700);
        glPushMatrix();
        glLoadIdentity();
        for state in [0x0b71, 0x0b44, 0x0be2, 0x0c11, 0x0b90] {
            glDisable(state);
        }
        glColorMask(1, 1, 1, 1);
    }
    let result = (|| {
        let mut max_error = 0.0_f32;
        let mut unshadowed = [0_f32; (SIZE * SIZE * 4) as usize];
        let mut max_shadow_difference = 0.0_f32;
        let mut min_shadow_difference = f32::MAX;
        program.set_directional_shadow(None);
        target.begin()?;
        unsafe {
            glDisable(0x0b71);
            glClearColor(0., 0., 0., 0.);
            glClear(0x4000 | 0x0100);
        }
        renderer.render_culled(
            &scene,
            &mut device,
            &program,
            GlSceneView {
                max_instances: 16,
                material_frame: MaterialFrame::from_scene_lighting(identity, [0.; 3], light)?,
            },
        )?;
        unsafe {
            glReadPixels(
                0,
                0,
                SIZE,
                SIZE,
                0x1908,
                0x1406,
                unshadowed.as_mut_ptr().cast(),
            );
        }
        target.end([SIZE as u32; 2])?;
        for (count, splits) in [
            (1, [0.6, 0.9, 1.5]),
            (3, [0.6, 0.9, 1.5]),
            (3, [0.5, 0.7, 1.0]),
            (3, [0.2, 0.3, 0.8]),
            (3, [0.2, 0.3, 0.45]),
        ] {
            let binding = shadows::Binding {
                textures: [maps[0], maps[1], maps[2]],
                matrices: [texture_matrix; 3],
                texel: 1. / MAP as f32,
                bias_scales: [1. / MAP as f32; 3],
                splits,
                count,
            };
            if !crate::bloom::begin(SIZE, SIZE, false, false) {
                return Err("Editor HDR target unavailable for shadow comparison".into());
            }
            unsafe {
                glDisable(0x0b71);
                active_texture(0x84c0);
                glBindTexture(0x0de1, 0);
            }
            normal_preview::invalidate_shadow_bindings();
            if !normal_preview::enable(Default::default(), material, light, Some(binding), false) {
                return Err("Editor shadow shader unavailable".into());
            }
            unsafe {
                glBegin(0x0007);
                glNormal3f(normal[0], normal[1], normal[2]);
                for (x, y) in [(-0.9, -0.9), (0.9, -0.9), (0.9, 0.9), (-0.9, 0.9)] {
                    glVertex3f(x, y, -0.5 + 0.12 * x + 0.08 * y);
                }
                glEnd();
            }
            normal_preview::disable();
            let mut editor = [0_f32; (SIZE * SIZE * 4) as usize];
            unsafe {
                glReadPixels(0, 0, SIZE, SIZE, 0x1908, 0x1406, editor.as_mut_ptr().cast());
            }
            crate::bloom::finish(
                0,
                0,
                SIZE,
                SIZE,
                gana_core::PostProcessing {
                    bloom: false,
                    ..Default::default()
                },
                [0.; 2],
            );
            target.begin()?;
            unsafe {
                glDisable(0x0b71);
                glClearColor(0., 0., 0., 0.);
                glClear(0x4000 | 0x0100);
                active_texture(0x84c0 + gana_runtime::SHADOW_TEXTURE_UNIT);
                glBindTexture(0x0de1, if count == 1 { maps[0] } else { maps[3] });
                active_texture(0x84c0);
            }
            program.set_directional_shadow(Some(DirectionalShadow {
                clip: shadow_clip,
                cascades: if count == 3 {
                    Some(DirectionalShadowCascades {
                        clips: [shadow_clip; 3],
                        splits,
                    })
                } else {
                    None
                },
            }));
            renderer.render_culled(
                &scene,
                &mut device,
                &program,
                GlSceneView {
                    max_instances: 16,
                    material_frame: MaterialFrame::from_scene_lighting(identity, [0.; 3], light)?,
                },
            )?;
            let mut runtime = [0_f32; (SIZE * SIZE * 4) as usize];
            unsafe {
                glReadPixels(
                    0,
                    0,
                    SIZE,
                    SIZE,
                    0x1908,
                    0x1406,
                    runtime.as_mut_ptr().cast(),
                );
            }
            target.end([SIZE as u32; 2])?;
            for y in 2..SIZE - 2 {
                for x in 2..SIZE - 2 {
                    let offset = ((y * SIZE + x) * 4) as usize;
                    if editor[offset + 3] < 0.99 || runtime[offset + 3] < 0.99 {
                        return Err(format!("Shadow parity sample missing at {x},{y}"));
                    }
                    let shadow_difference = unshadowed[offset] - runtime[offset];
                    max_shadow_difference = max_shadow_difference.max(shadow_difference);
                    min_shadow_difference = min_shadow_difference.min(shadow_difference);
                    for channel in 0..3 {
                        let a = editor[offset + channel];
                        let b = runtime[offset + channel];
                        let error = (a - b).abs();
                        max_error = max_error.max(error);
                        if !a.is_finite() || !b.is_finite() || error > 0.004 + b.abs() * 0.02 {
                            return Err(format!("Shadow parity mismatch count {count}, splits {splits:?}, pixel {x},{y}: editor {a}, runtime {b}"));
                        }
                    }
                }
            }
        }
        if max_shadow_difference < 0.01 || min_shadow_difference > 0.001 {
            return Err(format!("Shadow fixture lacks lit or shadowed samples: {min_shadow_difference} to {max_shadow_difference}"));
        }
        println!("Editor/runtime shadow parity: 5 configurations, max HDR error {max_error}, shadow response {min_shadow_difference} to {max_shadow_difference}");
        Ok(())
    })();
    unsafe {
        active_texture(0x84c0);
        glDeleteTextures(4, maps.as_ptr());
        glMatrixMode(0x1700);
        glPopMatrix();
        glMatrixMode(0x1701);
        glPopMatrix();
        glMatrixMode(0x1700);
        glEnable(0x0b71);
    }
    result
}

/// Render a floating-point HDR value through the runtime shader on the current
/// editor WGL context and compare the display pixel against the CPU reference.
pub unsafe fn run(width: i32, height: i32) -> Result<(), String> {
    if width < 1 || height < 1 {
        return Err("Tone-map GPU smoke test needs a visible editor window".into());
    }
    let (target_api, mapper_api) = unsafe { apis()? };
    let mut target = unsafe { GlHdrTarget::new(target_api, 1024 * 1024) };
    target.resize(8, 8)?;
    let material_api = mapper_api.program;
    let mapper = unsafe { GlToneMapper::new(mapper_api)? };
    target.resize(16, 12)?;
    let resized_bytes = target.bytes();
    target.resize(8, 8)?;
    let resize_error = unsafe { crate::native::glGetError() };
    println!(
        "Runtime HDR target resize -- size {:?}, payload {} bytes, GL error 0x{resize_error:04x}",
        target.size(),
        target.bytes()
    );
    if resized_bytes != 16 * 12 * 12 || target.size() != [8, 8] || resize_error != 0 {
        return Err("Runtime HDR target resize did not recreate its attachments".into());
    }
    let (srgb_framebuffer, srgb_texture) = unsafe { srgb_output()? };
    type BindFramebuffer = unsafe extern "system" fn(u32, u32);
    let bind_framebuffer = unsafe { load::<BindFramebuffer>(b"glBindFramebuffer\0")? };
    type GenNames = unsafe extern "system" fn(i32, *mut u32);
    type BindName = unsafe extern "system" fn(u32);
    type DeleteNames = unsafe extern "system" fn(i32, *const u32);
    type ActiveTexture = unsafe extern "system" fn(u32);
    type UseProgram = unsafe extern "system" fn(u32);
    let gen_vaos = unsafe { load::<GenNames>(b"glGenVertexArrays\0")? };
    let bind_vao = unsafe { load::<BindName>(b"glBindVertexArray\0")? };
    let delete_vaos = unsafe { load::<DeleteNames>(b"glDeleteVertexArrays\0")? };
    let active_texture = unsafe { load::<ActiveTexture>(b"glActiveTexture\0")? };
    let use_program = unsafe { load::<UseProgram>(b"glUseProgram\0")? };
    let sentinel_program = unsafe { sentinel_program()? };
    let mut sentinel_vao = 0;
    let mut sentinel_texture = 0;
    let (mut original_active_texture, mut original_vao, mut original_texture, mut original_program) =
        (0, 0, 0, 0);
    let mut original_color_mask = [0; 4];
    let original_srgb_enabled = unsafe { crate::native::glIsEnabled(0x8db9) };
    unsafe {
        crate::native::glGetIntegerv(0x84e0, &mut original_active_texture);
        crate::native::glGetIntegerv(0x85b5, &mut original_vao);
        crate::native::glGetIntegerv(0x8b8d, &mut original_program);
        crate::native::glGetBooleanv(0x0c23, original_color_mask.as_mut_ptr());
        active_texture(0x84c0);
        crate::native::glGetIntegerv(0x8069, &mut original_texture);
        gen_vaos(1, &mut sentinel_vao);
        crate::native::glGenTextures(1, &mut sentinel_texture);
        crate::native::glBindTexture(0x0de1, sentinel_texture);
        active_texture(0x84c3);
        bind_vao(sentinel_vao);
        use_program(sentinel_program);
    }
    if sentinel_vao == 0 || sentinel_texture == 0 {
        return Err("Could not create GPU state sentinels".into());
    }

    type ClearBuffer = unsafe extern "system" fn(u32, i32, *const f32);
    let clear_buffer = unsafe { load::<ClearBuffer>(b"glClearBufferfv\0")? };
    let pixel_x = width / 2;
    let pixel_y = height / 2;
    let cases = [
        ([4.0_f32, 1.5, 0.4], 0.0, true, false),
        ([0.15_f32, 0.35, 0.7], 0.0, true, false),
        ([0.15_f32, 0.35, 0.7], 1.0, true, false),
        ([0.15_f32, 0.35, 0.7], 1.0, false, true),
    ];
    let mut results = Vec::new();
    let sample_points = [
        (1, 1),
        (width - 2, 1),
        (1, height - 2),
        (width - 2, height - 2),
        (pixel_x, pixel_y),
    ];
    let quadrants = [
        [0.15_f32, 0.03, 0.02],
        [0.03_f32, 0.15, 0.02],
        [0.02_f32, 0.03, 0.15],
        [1.4_f32, 0.65, 0.2],
    ];
    for (case_index, (hdr, exposure, encode_srgb, use_srgb_framebuffer)) in
        cases.into_iter().enumerate()
    {
        target.begin()?;
        unsafe { crate::native::glColorMask(1, 1, 1, 1) };
        if case_index == 0 {
            unsafe { crate::native::glEnable(0x0c11) };
            for (index, rgb) in quadrants.into_iter().enumerate() {
                let color = [rgb[0], rgb[1], rgb[2], 1.0];
                unsafe {
                    crate::native::glScissor((index % 2) as i32 * 4, (index / 2) as i32 * 4, 4, 4);
                    clear_buffer(0x1800, 0, color.as_ptr());
                }
            }
            unsafe { crate::native::glDisable(0x0c11) };
        } else {
            let clear = [hdr[0], hdr[1], hdr[2], 1.0];
            unsafe { clear_buffer(0x1800, 0, clear.as_ptr()) };
        }
        target.end([width as u32, height as u32])?;
        let output_size = if use_srgb_framebuffer {
            unsafe {
                bind_framebuffer(0x8d40, srgb_framebuffer);
                crate::native::glViewport(0, 0, 8, 8);
                crate::native::glEnable(0x8db9);
            }
            [8, 8]
        } else {
            unsafe {
                bind_framebuffer(0x8d40, 0);
                crate::native::glViewport(0, 0, width, height);
                crate::native::glDisable(0x8db9);
            }
            [width, height]
        };
        let points = [
            (1, 1),
            (output_size[0] - 2, 1),
            (1, output_size[1] - 2),
            (output_size[0] - 2, output_size[1] - 2),
            (output_size[0] / 2, output_size[1] / 2),
        ];
        let tone = ToneMapper::new(exposure)?;
        unsafe {
            crate::native::glEnable(0x0b71);
            crate::native::glEnable(0x0be2);
            crate::native::glEnable(0x0c11);
            crate::native::glEnable(0x0b90);
            crate::native::glEnable(0x0b44);
            crate::native::glEnable(0x8c89);
            crate::native::glColorMask(0, 1, 0, 1);
        }
        mapper.composite(&target, tone, encode_srgb)?;
        let mut mask_after = [0; 4];
        let restored = unsafe {
            crate::native::glGetBooleanv(0x0c23, mask_after.as_mut_ptr());
            crate::native::glIsEnabled(0x0b71) != 0
                && crate::native::glIsEnabled(0x0be2) != 0
                && crate::native::glIsEnabled(0x0c11) != 0
                && crate::native::glIsEnabled(0x0b90) != 0
                && crate::native::glIsEnabled(0x0b44) != 0
                && crate::native::glIsEnabled(0x8c89) != 0
                && mask_after == [0, 1, 0, 1]
        };
        let mut active_after = 0;
        let mut vao_after = 0;
        let mut texture_after = 0;
        let mut program_after = 0;
        unsafe {
            crate::native::glGetIntegerv(0x84e0, &mut active_after);
            crate::native::glGetIntegerv(0x85b5, &mut vao_after);
            crate::native::glGetIntegerv(0x8b8d, &mut program_after);
            active_texture(0x84c0);
            crate::native::glGetIntegerv(0x8069, &mut texture_after);
            active_texture(active_after as u32);
        }
        let restored = restored
            && active_after == 0x84c3
            && vao_after == sentinel_vao as i32
            && texture_after == sentinel_texture as i32
            && program_after == sentinel_program as i32;
        unsafe {
            crate::native::glDisable(0x0b71);
            crate::native::glDisable(0x0be2);
            crate::native::glDisable(0x0c11);
            crate::native::glDisable(0x0b90);
            crate::native::glDisable(0x0b44);
            crate::native::glDisable(0x8c89);
            crate::native::glColorMask(1, 1, 1, 1);
        }
        unsafe { glFinish() };
        let point_count = if case_index == 0 {
            4
        } else {
            sample_points.len()
        };
        let mut pixels = Vec::with_capacity(point_count);
        for &(x, y) in points.iter().take(point_count) {
            let mut pixel = [0_u8; 4];
            unsafe {
                glReadPixels(x, y, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast());
            }
            pixels.push(pixel);
        }
        let colors = if case_index == 0 {
            quadrants.to_vec()
        } else {
            vec![hdr; point_count]
        };
        let output_srgb = encode_srgb || use_srgb_framebuffer;
        let expected: Vec<[f32; 3]> = colors
            .into_iter()
            .map(|color| {
                if output_srgb {
                    tone.map_srgb(color)
                } else {
                    tone.map_linear(color)
                }
            })
            .collect::<Result<_, _>>()?;
        let error = unsafe { glGetError() };
        let matched = pixels
            .iter()
            .zip(&expected)
            .filter(|(pixel, expected)| {
                pixel[..3]
                    .iter()
                    .zip(*expected)
                    .all(|(actual, reference)| actual.abs_diff(expected_byte(*reference)) <= 3)
                    && pixel[3] == 255
            })
            .count();
        let matches = matched == point_count;
        let pixel = pixels.last().copied().unwrap_or_default();
        println!(
            "Runtime GPU tone-map -- exposure {exposure:+.1} EV, shader sRGB {encode_srgb}, sRGB framebuffer {use_srgb_framebuffer}, {matched}/{point_count} spatial pixels, sample {pixel:?}, GL error 0x{error:04x}"
        );
        if error != 0 || !matches || !restored {
            return Err("Runtime GPU tone-map output or GL state differs from reference".into());
        }
        results.push(pixel);
    }
    if results[1] == results[2] {
        return Err("Runtime GPU tone-map exposure did not change the display pixel".into());
    }
    if results[2][..3] != results[3][..3] {
        return Err("Runtime GPU and framebuffer sRGB outputs did not match".into());
    }
    let _mesh_pixel =
        unsafe { mesh_to_hdr_smoke(&mut target, &mapper, material_api, width, height)? };
    unsafe { clustered_light_smoke(&target, &mapper, material_api, width, height)? };
    unsafe { material_response_smoke(&mut target, material_api)? };
    unsafe { editor_material_parity_smoke(&mut target, material_api)? };
    unsafe { editor_shadow_parity_smoke(&mut target, material_api)? };
    unsafe { editor_shadow_cutout_smoke(&mut target, material_api)? };
    unsafe { crate::render::virtual_texture_smoke()? };
    unsafe { anisotropy_smoke(&mut target, material_api)? };
    unsafe { virtual_anisotropy_smoke(&mut target, material_api)? };
    let (minimum_ns, median_ns) = unsafe { time_composites(&mapper, &target, width, height)? };
    println!(
        "Runtime GPU tone-map timing -- 24 draws, minimum {:.1} us, median {:.1} us",
        minimum_ns as f64 / 1000.0,
        median_ns as f64 / 1000.0
    );
    unsafe {
        bind_framebuffer(0x8d40, 0);
        if original_srgb_enabled != 0 {
            crate::native::glEnable(0x8db9);
        } else {
            crate::native::glDisable(0x8db9);
        }
        crate::native::glColorMask(
            original_color_mask[0],
            original_color_mask[1],
            original_color_mask[2],
            original_color_mask[3],
        );
        crate::native::glDeleteTextures(1, &srgb_texture);
        let delete_framebuffer: unsafe extern "system" fn(i32, *const u32) =
            load::<unsafe extern "system" fn(i32, *const u32)>(b"glDeleteFramebuffers\0")?;
        delete_framebuffer(1, &srgb_framebuffer);
        active_texture(0x84c0);
        crate::native::glBindTexture(0x0de1, original_texture as u32);
        active_texture(original_active_texture as u32);
        bind_vao(original_vao as u32);
        use_program(original_program as u32);
        crate::native::glDeleteTextures(1, &sentinel_texture);
        delete_vaos(1, &sentinel_vao);
        let delete_program: unsafe extern "system" fn(u32) =
            load::<unsafe extern "system" fn(u32)>(b"glDeleteProgram\0")?;
        delete_program(sentinel_program);
    }
    Ok(())
}
