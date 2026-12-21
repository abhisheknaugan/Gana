//! HDR viewport rendering and a half-resolution separable bloom preview.
use crate::native::*;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr,
};

const FRAMEBUFFER: u32 = 0x8d40;
const COLOR_ATTACHMENT: u32 = 0x8ce0;
const RENDERBUFFER: u32 = 0x8d41;
const TEXTURE: u32 = 0x0de1;

const VERTEX: &str = r#"#version 120
varying vec2 uv;
void main() {
    gl_Position = gl_Vertex;
    uv = gl_Vertex.xy * 0.5 + 0.5;
}"#;
const FRAGMENT: &str = r#"#version 120
varying vec2 uv;
uniform sampler2D source;
uniform sampler2D blur;
uniform vec2 texel;
uniform int pass;
uniform float threshold;
uniform float strength;
uniform int aa_quality;
uniform int bloom_enabled;
uniform vec2 scene_texel;
vec3 bright(vec3 c) {
    float peak = max(c.r, max(c.g, c.b));
    float knee = clamp(peak - threshold * 0.75, 0.0, threshold * 0.5);
    float contribution = max(peak - threshold, knee * knee / (threshold * 0.5));
    return c * max(contribution, 0.0) / max(peak, 0.00001);
}
vec3 linear_to_srgb(vec3 c) {
    return mix(12.92 * c, 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - 0.055,
               step(vec3(0.0031308), c));
}
vec3 gaussian(vec2 step_uv) {
    vec3 c = texture2D(source, uv).rgb * 0.227027;
    c += (texture2D(source, uv + step_uv * 1.384615).rgb
        + texture2D(source, uv - step_uv * 1.384615).rgb) * 0.316216;
    c += (texture2D(source, uv + step_uv * 3.230769).rgb
        + texture2D(source, uv - step_uv * 3.230769).rgb) * 0.070270;
    return c;
}
vec3 display_color(vec2 p, vec3 glow) {
    vec3 hdr = max(texture2D(source, p).rgb + glow * strength, vec3(0.0));
    float peak = max(hdr.r, max(hdr.g, hdr.b));
    if (peak > 0.8) {
        float mapped = 0.8 + 0.2 * (1.0 - exp(-(peak - 0.8) / 0.2));
        hdr *= mapped / peak;
    }
    return linear_to_srgb(clamp(hdr, 0.0, 1.0));
}
float luma(vec3 c) { return dot(c, vec3(0.299, 0.587, 0.114)); }
vec3 antialias(vec2 p, vec3 glow) {
    vec3 center = display_color(p, glow);
    vec2 t = scene_texel;
    float nw = luma(display_color(p + vec2(-t.x, t.y), glow));
    float ne = luma(display_color(p + vec2(t.x, t.y), glow));
    float sw = luma(display_color(p + vec2(-t.x, -t.y), glow));
    float se = luma(display_color(p + vec2(t.x, -t.y), glow));
    float m = luma(center);
    float lo = min(m, min(min(nw, ne), min(sw, se)));
    float hi = max(m, max(max(nw, ne), max(sw, se)));
    if (hi - lo < max(0.0312, hi * 0.125)) return center;
    vec2 dir = vec2(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    float reduce = max((nw + ne + sw + se) * (0.25 / 8.0), 1.0 / 128.0);
    float inv = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * inv, vec2(-4.0), vec2(4.0)) * t;
    vec3 a = 0.5 * (display_color(p + dir * (-1.0 / 6.0), glow)
                  + display_color(p + dir * (1.0 / 6.0), glow));
    if (aa_quality == 1) return a;
    vec3 b = a * 0.5 + 0.25 * (display_color(p - dir * 0.5, glow)
                               + display_color(p + dir * 0.5, glow));
    float lb = luma(b);
    return (lb < lo || lb > hi) ? a : b;
}
void main() {
    if (pass == 0) {
        vec3 c = vec3(0.0);
        c += bright(texture2D(source, uv + texel * vec2(-0.5, -0.5)).rgb);
        c += bright(texture2D(source, uv + texel * vec2( 0.5, -0.5)).rgb);
        c += bright(texture2D(source, uv + texel * vec2(-0.5,  0.5)).rgb);
        c += bright(texture2D(source, uv + texel * vec2( 0.5,  0.5)).rgb);
        gl_FragColor = vec4(c * 0.25, 1.0);
    } else if (pass == 1) {
        gl_FragColor = vec4(gaussian(vec2(texel.x, 0.0)), 1.0);
    } else {
        vec3 glow = vec3(0.0);
        if (bloom_enabled != 0) {
            vec2 d = vec2(0.0, texel.y);
            glow = texture2D(blur, uv).rgb * 0.227027;
            glow += (texture2D(blur, uv + d * 1.384615).rgb
                   + texture2D(blur, uv - d * 1.384615).rgb) * 0.316216;
            glow += (texture2D(blur, uv + d * 3.230769).rgb
                   + texture2D(blur, uv - d * 3.230769).rgb) * 0.070270;
        }
        vec3 color = aa_quality == 0 ? display_color(uv, glow) : antialias(uv, glow);
        gl_FragColor = vec4(color, 1.0);
    }
}"#;

type Gen = unsafe extern "system" fn(i32, *mut u32);
type Delete = unsafe extern "system" fn(i32, *const u32);
type Bind = unsafe extern "system" fn(u32, u32);
type AttachTexture = unsafe extern "system" fn(u32, u32, u32, u32, i32);
type AttachBuffer = unsafe extern "system" fn(u32, u32, u32, u32);
type Storage = unsafe extern "system" fn(u32, u32, i32, i32);
type Check = unsafe extern "system" fn(u32) -> u32;
type Create = unsafe extern "system" fn(u32) -> u32;
type Source = unsafe extern "system" fn(u32, i32, *const *const u8, *const i32);
type One = unsafe extern "system" fn(u32);
type Get = unsafe extern "system" fn(u32, u32, *mut i32);
type NewProgram = unsafe extern "system" fn() -> u32;
type Attach = unsafe extern "system" fn(u32, u32);
type Location = unsafe extern "system" fn(u32, *const u8) -> i32;
type UniformI = unsafe extern "system" fn(i32, i32);
type Uniform2 = unsafe extern "system" fn(i32, f32, f32);

struct Api {
    gen_fb: Gen,
    delete_fb: Delete,
    bind_fb: Bind,
    attach_texture: AttachTexture,
    check: Check,
    gen_rb: Gen,
    delete_rb: Delete,
    bind_rb: Bind,
    storage: Storage,
    attach_rb: AttachBuffer,
    create_shader: Create,
    shader_source: Source,
    compile: One,
    shader_iv: Get,
    delete_shader: One,
    create_program: NewProgram,
    attach: Attach,
    link: One,
    program_iv: Get,
    delete_program: One,
    use_program: One,
    location: Location,
    uniform_i: UniformI,
    uniform2: Uniform2,
    uniform1: unsafe extern "system" fn(i32, f32),
    active_texture: One,
}

unsafe fn load_api() -> Option<Api> {
    macro_rules! load {
        ($name:literal, $ty:ty) => {{
            let p = wglGetProcAddress(concat!($name, "\0").as_ptr());
            if p.is_null() || p as usize <= 3 || p as usize == usize::MAX {
                return None;
            }
            std::mem::transmute::<*const c_void, $ty>(p)
        }};
    }
    Some(Api {
        gen_fb: load!("glGenFramebuffers", Gen),
        delete_fb: load!("glDeleteFramebuffers", Delete),
        bind_fb: load!("glBindFramebuffer", Bind),
        attach_texture: load!("glFramebufferTexture2D", AttachTexture),
        check: load!("glCheckFramebufferStatus", Check),
        gen_rb: load!("glGenRenderbuffers", Gen),
        delete_rb: load!("glDeleteRenderbuffers", Delete),
        bind_rb: load!("glBindRenderbuffer", Bind),
        storage: load!("glRenderbufferStorage", Storage),
        attach_rb: load!("glFramebufferRenderbuffer", AttachBuffer),
        create_shader: load!("glCreateShader", Create),
        shader_source: load!("glShaderSource", Source),
        compile: load!("glCompileShader", One),
        shader_iv: load!("glGetShaderiv", Get),
        delete_shader: load!("glDeleteShader", One),
        create_program: load!("glCreateProgram", NewProgram),
        attach: load!("glAttachShader", Attach),
        link: load!("glLinkProgram", One),
        program_iv: load!("glGetProgramiv", Get),
        delete_program: load!("glDeleteProgram", One),
        use_program: load!("glUseProgram", One),
        location: load!("glGetUniformLocation", Location),
        uniform_i: load!("glUniform1i", UniformI),
        uniform2: load!("glUniform2f", Uniform2),
        uniform1: load!("glUniform1f", unsafe extern "system" fn(i32, f32)),
        active_texture: load!("glActiveTexture", One),
    })
}

impl Api {
    unsafe fn program(&self) -> Option<u32> {
        let mut shaders = Vec::new();
        for (kind, source) in [(0x8b31, VERTEX), (0x8b30, FRAGMENT)] {
            let shader = (self.create_shader)(kind);
            if shader == 0 {
                break;
            }
            shaders.push(shader);
            let p = source.as_ptr();
            let len = source.len() as i32;
            (self.shader_source)(shader, 1, &p, &len);
            (self.compile)(shader);
            let mut ok = 0;
            (self.shader_iv)(shader, 0x8b81, &mut ok);
            if ok == 0 {
                break;
            }
        }
        let mut valid = shaders.len() == 2;
        for &shader in &shaders {
            let mut ok = 0;
            (self.shader_iv)(shader, 0x8b81, &mut ok);
            valid &= ok != 0;
        }
        let program = if valid {
            let p = (self.create_program)();
            if p != 0 {
                for &s in &shaders {
                    (self.attach)(p, s);
                }
                (self.link)(p);
                let mut ok = 0;
                (self.program_iv)(p, 0x8b82, &mut ok);
                if ok == 0 {
                    (self.delete_program)(p);
                    0
                } else {
                    p
                }
            } else {
                0
            }
        } else {
            0
        };
        for s in shaders {
            (self.delete_shader)(s);
        }
        (program != 0).then_some(program)
    }
    unsafe fn location(&self, program: u32, name: &str) -> i32 {
        let mut bytes = name.as_bytes().to_vec();
        bytes.push(0);
        (self.location)(program, bytes.as_ptr())
    }
}

struct Targets {
    api: Api,
    size: (i32, i32),
    bloom: bool,
    fb: [u32; 3],
    tex: [u32; 3],
    depth: u32,
    program: u32,
    source: i32,
    blur: i32,
    texel: i32,
    pass: i32,
    threshold: i32,
    strength: i32,
    aa_quality: i32,
    bloom_enabled: i32,
    scene_texel: i32,
}

impl Targets {
    unsafe fn new(w: i32, h: i32, bloom: bool) -> Option<Self> {
        let api = load_api()?;
        let program = api.program()?;
        let mut t = Self {
            source: api.location(program, "source"),
            blur: api.location(program, "blur"),
            texel: api.location(program, "texel"),
            pass: api.location(program, "pass"),
            threshold: api.location(program, "threshold"),
            strength: api.location(program, "strength"),
            aa_quality: api.location(program, "aa_quality"),
            bloom_enabled: api.location(program, "bloom_enabled"),
            scene_texel: api.location(program, "scene_texel"),
            api,
            size: (w, h),
            bloom,
            fb: [0; 3],
            tex: [0; 3],
            depth: 0,
            program,
        };
        let count = if bloom { 3 } else { 1 };
        (t.api.gen_fb)(count, t.fb.as_mut_ptr());
        glGenTextures(count, t.tex.as_mut_ptr());
        (t.api.gen_rb)(1, &mut t.depth);
        if t.fb[..count as usize].contains(&0)
            || t.tex[..count as usize].contains(&0)
            || t.depth == 0
        {
            t.destroy();
            return None;
        }
        (t.api.bind_rb)(RENDERBUFFER, t.depth);
        (t.api.storage)(RENDERBUFFER, 0x81a6, w, h);
        let mut complete = true;
        for i in 0..count as usize {
            let (width, height) = if i == 0 {
                (w, h)
            } else {
                ((w + 1) / 2, (h + 1) / 2)
            };
            glBindTexture(TEXTURE, t.tex[i]);
            glTexParameteri(TEXTURE, 0x2801, 0x2601);
            glTexParameteri(TEXTURE, 0x2800, 0x2601);
            glTexParameteri(TEXTURE, 0x2802, 0x812f);
            glTexParameteri(TEXTURE, 0x2803, 0x812f);
            glTexImage2D(
                TEXTURE,
                0,
                0x881a,
                width,
                height,
                0,
                0x1908,
                0x1406,
                ptr::null(),
            );
            (t.api.bind_fb)(FRAMEBUFFER, t.fb[i]);
            (t.api.attach_texture)(FRAMEBUFFER, COLOR_ATTACHMENT, TEXTURE, t.tex[i], 0);
            if i == 0 {
                (t.api.attach_rb)(FRAMEBUFFER, 0x8d00, RENDERBUFFER, t.depth);
            }
            complete &= (t.api.check)(FRAMEBUFFER) == 0x8cd5;
        }
        (t.api.bind_fb)(FRAMEBUFFER, 0);
        (t.api.bind_rb)(RENDERBUFFER, 0);
        glBindTexture(TEXTURE, 0);
        if !complete {
            t.destroy();
            return None;
        }
        Some(t)
    }
    unsafe fn destroy(&self) {
        (self.api.delete_fb)(3, self.fb.as_ptr());
        glDeleteTextures(3, self.tex.as_ptr());
        (self.api.delete_rb)(1, &self.depth);
        (self.api.delete_program)(self.program);
    }
    unsafe fn quad() {
        glBegin(0x0007);
        for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            glVertex3f(x, y, 0.);
        }
        glEnd();
    }
}

thread_local! {
    static TARGETS: RefCell<Option<Targets>> = const { RefCell::new(None) };
    static FAILED: Cell<Option<(i32,i32,bool)>> = const { Cell::new(None) };
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

pub fn linear_output() -> bool {
    ACTIVE.get()
}

pub fn available() -> bool {
    TARGETS.with(|cell| cell.borrow().is_some())
}

pub fn begin(w: i32, h: i32, bloom: bool) -> bool {
    if w < 2
        || h < 2
        || i64::from(w) * i64::from(h) > 16_777_216
        || FAILED.get() == Some((w, h, bloom))
    {
        return false;
    }
    TARGETS.with(|cell| unsafe {
        let mut target = cell.borrow_mut();
        if target
            .as_ref()
            .is_some_and(|t| t.size != (w, h) || t.bloom != bloom)
        {
            target.take().unwrap().destroy();
        }
        if target.is_none() {
            *target = Targets::new(w, h, bloom);
            if target.is_none() {
                FAILED.set(Some((w, h, bloom)));
                return false;
            }
        }
        let t = target.as_ref().unwrap();
        (t.api.bind_fb)(FRAMEBUFFER, t.fb[0]);
        glViewport(0, 0, w, h);
        glDisable(0x0c11);
        glClearColor(0.0035, 0.0035, 0.0035, 1.);
        glClear(0x4000 | 0x0100);
        ACTIVE.set(true);
        true
    })
}

pub fn finish(x: i32, y: i32, w: i32, h: i32, settings: gana_core::PostProcessing) {
    if !ACTIVE.replace(false) {
        return;
    }
    TARGETS.with(|cell| unsafe {
        let targets = cell.borrow();
        let t = targets.as_ref().unwrap();
        let a = &t.api;
        let (sw, sh) = t.size;
        let (hw, hh) = ((sw + 1) / 2, (sh + 1) / 2);
        glDisable(0x0b71);
        glDisable(0x0be2);
        glDisable(0x0c11);
        (a.use_program)(t.program);
        (a.uniform_i)(t.source, 0);
        (a.uniform_i)(t.blur, 1);
        (a.uniform1)(t.threshold, settings.threshold);
        (a.uniform1)(t.strength, settings.strength);
        (a.uniform_i)(t.bloom_enabled, i32::from(settings.bloom));
        (a.uniform_i)(
            t.aa_quality,
            match settings.antialiasing {
                gana_core::Antialiasing::Off => 0,
                gana_core::Antialiasing::FxaaLow => 1,
                gana_core::Antialiasing::FxaaHigh => 2,
            },
        );
        (a.uniform2)(t.scene_texel, 1. / sw as f32, 1. / sh as f32);
        for pass in (if settings.bloom { 0 } else { 2 })..3 {
            let (fb, width, height, source, blur, tx, ty) = match pass {
                0 => (t.fb[1], hw, hh, t.tex[0], t.tex[0], sw, sh),
                1 => (t.fb[2], hw, hh, t.tex[1], t.tex[1], hw, hh),
                _ => (0, w, h, t.tex[0], t.tex[2], hw, hh),
            };
            (a.bind_fb)(FRAMEBUFFER, fb);
            glViewport(
                if pass == 2 { x } else { 0 },
                if pass == 2 { y } else { 0 },
                width,
                height,
            );
            (a.active_texture)(0x84c0);
            glBindTexture(TEXTURE, source);
            (a.active_texture)(0x84c1);
            glBindTexture(TEXTURE, blur);
            (a.uniform_i)(t.pass, pass);
            (a.uniform2)(t.texel, 1. / tx as f32, 1. / ty as f32);
            Targets::quad();
        }
        (a.use_program)(0);
        (a.active_texture)(0x84c1);
        glBindTexture(TEXTURE, 0);
        (a.active_texture)(0x84c0);
        glBindTexture(TEXTURE, 0);
        glEnable(0x0b71);
    });
}

pub fn shutdown() {
    ACTIVE.set(false);
    FAILED.set(None);
    TARGETS.with(|cell| unsafe {
        if let Some(t) = cell.borrow_mut().take() {
            t.destroy();
        }
    });
}
