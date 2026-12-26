use crate::{math::Camera, native::*};
use gana_core::SceneLighting;
use std::{cell::RefCell, ffi::c_void};

const VERTEX: &str = r#"#version 120
varying vec2 screen;
void main() {
    screen = gl_Vertex.xy;
    gl_Position = gl_Vertex;
}"#;

const FRAGMENT: &str = r#"#version 120
varying vec2 screen;
uniform vec3 rightDir, upDir, forwardDir, sunDir, skyColor, horizonColor;
uniform float aspect, tangent, exposure, linearOutput;
float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yxz + 33.33);
    return fract((q.x + q.y) * q.z);
}
float noise2(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f*f*(3.0-2.0*f);
    return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),
               mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);
}
float fbm(vec2 p) {
    float v=0.0, a=0.5;
    mat2 rot=mat2(0.8,-0.6,0.6,0.8);
    for(int i=0;i<5;i++) { v+=a*noise2(p); p=rot*p*2.03+vec2(13.1,7.7); a*=0.5; }
    return v;
}
vec3 encode(vec3 c) {
    return mix(12.92*c, 1.055*pow(max(c,vec3(0.0)),vec3(1.0/2.4))-0.055,
               step(vec3(0.0031308),c));
}
void main() {
    vec3 d=normalize(forwardDir+rightDir*screen.x*aspect*tangent+upDir*screen.y*tangent);
    float elevation=max(d.y,0.0);
    float mu=clamp(dot(d,normalize(sunDir)),-1.0,1.0);
    float angle=acos(mu);
    vec3 color=mix(horizonColor,skyColor,pow(clamp(elevation,0.0,1.0),0.42));
    color += vec3(1.0,0.70,0.36)*0.20*exp(-angle*4.0);
    if(d.y>0.015) {
        vec2 p=d.xz/(d.y+0.12)*2.8;
        float broad=fbm(p*0.65);
        float detail=fbm(p*2.0+vec2(17.2,3.4));
        float density=smoothstep(0.49,0.72,broad*0.77+detail*0.23);
        density*=smoothstep(0.015,0.19,d.y);
        float edge=smoothstep(0.42,0.66,broad);
        vec3 cloud=mix(vec3(0.54,0.62,0.70),vec3(0.95,0.96,0.97),edge);
        cloud+=vec3(0.24,0.17,0.08)*pow(max(mu,0.0),12.0);
        color=mix(color,cloud,density*0.82);
    }
    float disk=1.0-smoothstep(0.008,0.010,angle);
    color+=vec3(1.0,0.83,0.57)*(disk*2.5+0.30*exp(-angle*40.0));
    color*=exposure;
    if(linearOutput<0.5) color=encode(clamp(color,0.0,1.0));
    gl_FragColor=vec4(color,1.0);
}"#;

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
    locations: [i32; 10],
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
    let names: [&[u8]; 10] = [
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
/// Synchronous diagnostic only. This includes driver submission and GPU completion.
pub fn measure(camera: Camera, width: i32, height: i32, light: SceneLighting) -> Option<[f64; 3]> {
    if width < 1 || height < 1 {
        return None;
    }
    unsafe {
        glViewport(0, 0, width, height);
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
