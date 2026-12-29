use crate::{math::Camera, native::*};
use gana_core::SceneLighting;
use std::{cell::RefCell, ffi::c_void};

use gana_runtime::{SKY_FRAGMENT as FRAGMENT, SKY_VERTEX as VERTEX};

type CreateShader = unsafe extern "system" fn(u32) -> u32;
type Source = unsafe extern "system" fn(u32, i32, *const *const u8, *const i32);
type One = unsafe extern "system" fn(u32);
type GetIv = unsafe extern "system" fn(u32, u32, *mut i32);
type CreateProgram = unsafe extern "system" fn() -> u32;
type Attach = unsafe extern "system" fn(u32, u32);
type Location = unsafe extern "system" fn(u32, *const u8) -> i32;
type Uniform1 = unsafe extern "system" fn(i32, f32);
type Uniform3 = unsafe extern "system" fn(i32, f32, f32, f32);

struct Api {
    program: u32,
    use_program: One,
    delete_program: One,
    uniform1: Uniform1,
    uniform3: Uniform3,
    locations: [i32; 11],
}
thread_local! {
    static API: RefCell<Option<Option<Api>>> = const { RefCell::new(None) };
}

unsafe fn initialize() -> Option<Api> {
    macro_rules! load {
        ($name:literal, $ty:ty) => {{
            let p = wglGetProcAddress(concat!($name, "\0").as_ptr());
            if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                return None;
            }
            std::mem::transmute::<*const c_void, $ty>(p)
        }};
    }
    let create = load!("glCreateShader", CreateShader);
    let source = load!("glShaderSource", Source);
    let compile = load!("glCompileShader", One);
    let shader_iv = load!("glGetShaderiv", GetIv);
    let delete_shader = load!("glDeleteShader", One);
    let create_program = load!("glCreateProgram", CreateProgram);
    let attach = load!("glAttachShader", Attach);
    let link = load!("glLinkProgram", One);
    let program_iv = load!("glGetProgramiv", GetIv);
    let use_program = load!("glUseProgram", One);
    let delete_program = load!("glDeleteProgram", One);
    let location = load!("glGetUniformLocation", Location);
    let uniform1 = load!("glUniform1f", Uniform1);
    let uniform3 = load!("glUniform3f", Uniform3);
    let program = create_program();
    if program == 0 {
        return None;
    }
    let mut shaders = Vec::new();
    for (kind, text) in [(0x8b31, VERTEX), (0x8b30, FRAGMENT)] {
        let shader = create(kind);
        let ptr = text.as_ptr();
        let len = text.len() as i32;
        source(shader, 1, &ptr, &len);
        compile(shader);
        let mut ok = 0;
        shader_iv(shader, 0x8b81, &mut ok);
        if ok == 0 {
            delete_shader(shader);
            for s in shaders {
                delete_shader(s);
            }
            delete_program(program);
            eprintln!("Sky shader compilation failed");
            return None;
        }
        attach(program, shader);
        shaders.push(shader);
    }
    link(program);
    for shader in shaders {
        delete_shader(shader);
    }
    let mut ok = 0;
    program_iv(program, 0x8b82, &mut ok);
    if ok == 0 {
        delete_program(program);
        eprintln!("Sky shader link failed");
        return None;
    }
    let names: [&[u8]; 11] = [
        b"rightDir\0",
        b"upDir\0",
        b"forwardDir\0",
        b"sunDir\0",
        b"skyColor\0",
        b"horizonColor\0",
        b"aspect\0",
        b"tangent\0",
        b"exposure\0",
        b"linearOutput\0",
        b"cloudCoverage\0",
    ];
    let locations = names.map(|name| location(program, name.as_ptr()));
    Some(Api {
        program,
        use_program,
        delete_program,
        uniform1,
        uniform3,
        locations,
    })
}

/// Draw a per-pixel procedural atmosphere. Returns false on unsupported GL drivers.
pub fn draw(camera: Camera, width: i32, height: i32, light: SceneLighting, linear: bool) -> bool {
    API.with(|slot| {
        let mut slot = slot.borrow_mut();
        let api = slot.get_or_insert_with(|| unsafe { initialize() });
        let Some(api) = api.as_ref() else {
            return false;
        };
        let (r, u, f) = camera.basis();
        unsafe {
            glDisable(0x0b71);
            glDepthMask(0);
            (api.use_program)(api.program);
            for (i, v) in [
                r.array(),
                u.array(),
                f.array(),
                light.direction,
                light.environment.sky,
                light.environment.ground,
            ]
            .into_iter()
            .enumerate()
            {
                (api.uniform3)(api.locations[i], v[0], v[1], v[2]);
            }
            for (i, v) in [
                width as f32 / height.max(1) as f32,
                camera.tangent(),
                light.exposure.exp2(),
                if linear { 1. } else { 0. },
                light.cloud_coverage,
            ]
            .into_iter()
            .enumerate()
            {
                (api.uniform1)(api.locations[i + 6], v);
            }
            glBegin(0x0007);
            for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                glVertex3f(x, y, 0.);
            }
            glEnd();
            (api.use_program)(0);
            glDepthMask(1);
            glEnable(0x0b71);
        }
        true
    })
}

pub fn shutdown() {
    API.with(|slot| {
        if let Some(Some(api)) = slot.borrow_mut().take() {
            unsafe {
                (api.delete_program)(api.program);
            }
        }
    });
}

/// Compare the fallback display path with the HDR compositor on the active GL device.
pub fn tone_mapping_smoke() -> Result<(), String> {
    const SIZE: i32 = 64;
    let camera = Camera::default();
    let (_, _, forward) = camera.basis();
    let points = [(32, 32), (12, 45), (48, 20)];
    let read = || {
        points.map(|(x, y)| {
            let mut pixel = [0u8; 4];
            unsafe { glReadPixels(x, y, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast()) };
            pixel
        })
    };
    for exposure in [-3., 0., 2.] {
        for cloud_coverage in [0., 0.7] {
            let light = SceneLighting {
                direction: forward.array(),
                exposure,
                cloud_coverage,
                ..SceneLighting::default()
            };
            unsafe {
                glViewport(0, 0, SIZE, SIZE);
                glDisable(0x0c11);
                glDisable(0x0be2);
            }
            if !draw(camera, SIZE, SIZE, light, false) {
                return Err("Sky shader unavailable".into());
            }
            let direct = read();
            if !crate::bloom::begin(SIZE, SIZE, false, false) {
                return Err("HDR target unavailable for sky comparison".into());
            }
            if !draw(camera, SIZE, SIZE, light, true) {
                return Err("Linear sky shader unavailable".into());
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
            let hdr = read();
            for (a, b) in direct.iter().zip(hdr.iter()) {
                if a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 3) {
                    return Err(format!(
                        "Sky tone mapping mismatch at exposure {exposure}: {a:?} versus {b:?}"
                    ));
                }
            }
        }
    }
    println!("Sky direct and HDR tone mapping agree within 3 levels across 18 samples");
    Ok(())
}

/// Compare the editor sky with the runtime sky and runtime HDR compositor.
pub fn runtime_parity_smoke() -> Result<(), String> {
    use gana_runtime::{GlHdrTarget, GlSkyProgram, GlToneMapper, ToneMapper};

    const SIZE: i32 = 64;
    let (target_api, mapper_api) = unsafe { crate::gl_api::apis()? };
    let mut target = unsafe { GlHdrTarget::new(target_api, 1024 * 1024) };
    target.resize(SIZE as u32, SIZE as u32)?;
    let sky = unsafe { GlSkyProgram::new(mapper_api.program)? };
    let mapper = unsafe { GlToneMapper::new(mapper_api)? };
    let points = [(32, 32), (12, 45), (48, 20)];
    let read = || {
        points.map(|(x, y)| {
            let mut pixel = [0u8; 4];
            unsafe { glReadPixels(x, y, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast()) };
            pixel
        })
    };
    for camera in [
        Camera::default(),
        Camera {
            yaw: 1.3,
            pitch: 0.4,
            roll: 0.25,
            ..Camera::default()
        },
    ] {
        let runtime_camera = camera.render_camera([SIZE as u32; 2])?;
        let (_, _, forward) = camera.basis();
        for exposure in [-3., 0., 2.] {
            for cloud_coverage in [0., 0.7] {
                let light = SceneLighting {
                    direction: forward.array(),
                    exposure,
                    cloud_coverage,
                    ..SceneLighting::default()
                };
                unsafe {
                    glViewport(0, 0, SIZE, SIZE);
                    glDisable(0x0c11);
                    glDisable(0x0be2);
                    glDisable(0x8db9);
                }
                if !draw(camera, SIZE, SIZE, light, false) {
                    return Err("Editor sky shader unavailable".into());
                }
                let editor = read();
                target.begin()?;
                unsafe {
                    glDisable(0x0b71);
                    glDepthMask(0);
                    sky.bind(runtime_camera, light, true);
                    glBegin(0x0007);
                    for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                        glVertex3f(x, y, 0.);
                    }
                    glEnd();
                    sky.unbind();
                    glDepthMask(1);
                    glEnable(0x0b71);
                }
                target.end([SIZE as u32; 2])?;
                // Sky exposure is already applied in the linear sky shader.
                mapper.composite(&target, ToneMapper::default(), true)?;
                let runtime = read();
                for (a, b) in editor.iter().zip(runtime.iter()) {
                    if a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 3) {
                        return Err(format!("Editor and runtime sky differ at exposure {exposure}: {a:?} versus {b:?}"));
                    }
                }
            }
        }
    }
    println!("Editor and runtime sky agree within 3 levels across 36 samples");
    Ok(())
}
/// Synchronous diagnostic only. This includes driver submission and GPU completion.
pub fn measure(camera: Camera, width: i32, height: i32, light: SceneLighting) -> Option<[f64; 3]> {
    if width < 1 || height < 1 {
        return None;
    }
    unsafe {
        glViewport(0, 0, width, height);
    }
    let sky_camera = Camera {
        pitch: 0.65,
        ..camera
    };
    let mut coverage_pixels = [[0u8; 4]; 2];
    for (coverage, pixel) in [0., 1.].into_iter().zip(&mut coverage_pixels) {
        if !draw(
            sky_camera,
            width,
            height,
            SceneLighting {
                cloud_coverage: coverage,
                ..light
            },
            false,
        ) {
            return None;
        }
        unsafe {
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
    if coverage_pixels[0] == coverage_pixels[1] {
        return None;
    }
    for _ in 0..3 {
        if !draw(camera, width, height, light, false) {
            return None;
        }
        unsafe {
            glFinish();
        }
    }
    let mut samples = [0.; 20];
    for sample in &mut samples {
        let start = std::time::Instant::now();
        draw(camera, width, height, light, false);
        unsafe {
            glFinish();
        }
        *sample = start.elapsed().as_secs_f64() * 1000.;
    }
    samples.sort_by(f64::total_cmp);
    Some([samples[0], (samples[9] + samples[10]) * 0.5, samples[18]])
}
