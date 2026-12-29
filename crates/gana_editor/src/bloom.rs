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
uniform sampler2D depth_source;
uniform int contact_enabled;
uniform float contact_radius;
uniform float contact_strength;
float contact_factor;

float view_depth(float d) {
    const float near_z = 0.05;
    const float far_z = 5000.0;
    return (near_z * far_z) / (far_z * (1.0 - d) + near_z * d);
}
vec3 view_position(vec2 p, float depth) {
    float aspect = scene_texel.y / scene_texel.x;
    return vec3((p * 2.0 - 1.0) * vec2(0.41421356 * aspect, 0.41421356) * depth, depth);
}
float contact_shading(vec2 p) {
    float d = texture2D(depth_source, p).r;
    if (d >= 0.999999) return 1.0;
    float z = view_depth(d);
    vec3 center = view_position(p, z);
    vec2 dx = vec2(scene_texel.x, 0.0);
    vec2 dy = vec2(0.0, scene_texel.y);
    vec2 pr = min(p + dx, vec2(1.0));
    vec2 pl = max(p - dx, vec2(0.0));
    vec2 pu = min(p + dy, vec2(1.0));
    vec2 pd = max(p - dy, vec2(0.0));
    vec3 right = view_position(pr, view_depth(texture2D(depth_source, pr).r)) - center;
    vec3 left = center - view_position(pl, view_depth(texture2D(depth_source, pl).r));
    vec3 up = view_position(pu, view_depth(texture2D(depth_source, pu).r)) - center;
    vec3 down = center - view_position(pd, view_depth(texture2D(depth_source, pd).r));
    vec3 nx = abs(right.z) < abs(left.z) ? right : left;
    vec3 ny = abs(up.z) < abs(down.z) ? up : down;
    vec3 n = cross(nx, ny);
    float magnitude = length(n);
    if (magnitude < 0.0000001) return 1.0;
    n /= magnitude;
    if (dot(n, -center) < 0.0) n = -n;
    float radius = contact_radius;
    float pixels = clamp(radius / (2.0 * z * 0.41421356 * scene_texel.y), 1.0, 24.0);
    float total = 0.0;
    vec2 direction = vec2(1.0, 0.0);
    for (int i = 0; i < 8; i++) {
        for (int ring = 0; ring < 2; ring++) {
            float distance_scale = ring == 0 ? 0.4 : 0.9;
            vec2 q = p + direction * scene_texel * pixels * distance_scale;
            if (q.x > 0.0 && q.x < 1.0 && q.y > 0.0 && q.y < 1.0) {
                float sample_depth = texture2D(depth_source, q).r;
                if (sample_depth < 0.999999) {
                    vec3 delta = view_position(q, view_depth(sample_depth)) - center;
                    float len = length(delta);
                    if (len > 0.001 && len < radius) {
                        total += max(dot(n, delta) / len - 0.08, 0.0) * (1.0 - len / radius);
                    }
                }
            }
        }
        direction = vec2(direction.x * 0.70710678 - direction.y * 0.70710678,
                         direction.x * 0.70710678 + direction.y * 0.70710678);
    }
    return clamp(1.0 - total * (2.5 / 16.0) * contact_strength, 0.55, 1.0);
}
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
    vec3 hdr = max(texture2D(source, p).rgb * contact_factor + glow * strength, vec3(0.0));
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
        contact_factor = contact_enabled != 0 ? contact_shading(uv) : 1.0;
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
    contact: bool,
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
    depth_source: i32,
    contact_enabled: i32,
    contact_radius: i32,
    contact_strength: i32,
}

impl Targets {
    unsafe fn new(w: i32, h: i32, bloom: bool, contact: bool) -> Option<Self> {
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
            depth_source: api.location(program, "depth_source"),
            contact_enabled: api.location(program, "contact_enabled"),
            contact_radius: api.location(program, "contact_radius"),
            contact_strength: api.location(program, "contact_strength"),
            api,
            size: (w, h),
            bloom,
            contact,
            fb: [0; 3],
            tex: [0; 3],
            depth: 0,
            program,
        };
        let count = if bloom { 3 } else { 1 };
        (t.api.gen_fb)(count, t.fb.as_mut_ptr());
        glGenTextures(count, t.tex.as_mut_ptr());
        if contact {
            glGenTextures(1, &mut t.depth);
        } else {
            (t.api.gen_rb)(1, &mut t.depth);
        }
        if t.fb[..count as usize].contains(&0)
            || t.tex[..count as usize].contains(&0)
            || t.depth == 0
        {
            t.destroy();
            return None;
        }
        if contact {
            glBindTexture(TEXTURE, t.depth);
            glTexParameteri(TEXTURE, 0x2801, 0x2600);
            glTexParameteri(TEXTURE, 0x2800, 0x2600);
            glTexParameteri(TEXTURE, 0x2802, 0x812f);
            glTexParameteri(TEXTURE, 0x2803, 0x812f);
            glTexImage2D(TEXTURE, 0, 0x81a6, w, h, 0, 0x1902, 0x1405, ptr::null());
        } else {
            (t.api.bind_rb)(RENDERBUFFER, t.depth);
            (t.api.storage)(RENDERBUFFER, 0x81a6, w, h);
        }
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
                if contact {
                    (t.api.attach_texture)(FRAMEBUFFER, 0x8d00, TEXTURE, t.depth, 0);
                } else {
                    (t.api.attach_rb)(FRAMEBUFFER, 0x8d00, RENDERBUFFER, t.depth);
                }
            }
            complete &= (t.api.check)(FRAMEBUFFER) == 0x8cd5;
        }
        complete &= glGetError() == 0;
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
        if self.contact {
            glDeleteTextures(1, &self.depth);
        } else {
            (self.api.delete_rb)(1, &self.depth);
        }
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

#[derive(Clone, Copy)]
struct FailedTarget {
    key: (i32, i32, bool, bool),
    time: std::time::Instant,
}

thread_local! {
    static TARGETS: RefCell<Option<Targets>> = const { RefCell::new(None) };
    static FAILED: Cell<Option<FailedTarget>> = const { Cell::new(None) };
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

fn target_fits(w: i32, h: i32, texture_limit: i32, depth_limit: i32, viewport: [i32; 2]) -> bool {
    w >= 2
        && h >= 2
        && w <= texture_limit
        && h <= texture_limit
        && w <= depth_limit
        && h <= depth_limit
        && w <= viewport[0]
        && h <= viewport[1]
}

pub fn linear_output() -> bool {
    ACTIVE.get()
}

pub fn available() -> bool {
    TARGETS.with(|cell| cell.borrow().is_some())
}

pub fn begin(w: i32, h: i32, bloom: bool, contact: bool) -> bool {
    if w < 2
        || h < 2
        || FAILED.get().is_some_and(|failure| {
            failure.key == (w, h, bloom, contact)
                && failure.time.elapsed() < std::time::Duration::from_secs(2)
        })
    {
        return false;
    }
    TARGETS.with(|cell| unsafe {
        let mut target = cell.borrow_mut();
        if target
            .as_ref()
            .is_some_and(|t| t.size != (w, h) || t.bloom != bloom || t.contact != contact)
        {
            target.take().unwrap().destroy();
        }
        if target.is_none() {
            let mut texture_limit = 0;
            let mut depth_limit = 0;
            let mut viewport = [0; 2];
            glGetIntegerv(0x0d33, &mut texture_limit);
            glGetIntegerv(if contact { 0x0d33 } else { 0x84e8 }, &mut depth_limit);
            glGetIntegerv(0x0d3a, viewport.as_mut_ptr());
            if !target_fits(w, h, texture_limit, depth_limit, viewport) {
                return false;
            }
            *target = Targets::new(w, h, bloom, contact);
            if target.is_none() {
                FAILED.set(Some(FailedTarget {
                    key: (w, h, bloom, contact),
                    time: std::time::Instant::now(),
                }));
                return false;
            }
            FAILED.set(None);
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

pub fn finish(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    settings: gana_core::PostProcessing,
    contact: [f32; 2],
) {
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
        (a.uniform_i)(t.depth_source, 2);
        (a.uniform_i)(t.contact_enabled, i32::from(t.contact));
        (a.uniform1)(t.contact_radius, contact[0]);
        (a.uniform1)(t.contact_strength, contact[1]);
        if t.contact {
            (a.active_texture)(0x84c2);
            glBindTexture(TEXTURE, t.depth);
        }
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
        if t.contact {
            (a.active_texture)(0x84c2);
            glBindTexture(TEXTURE, 0);
        }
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

#[cfg(test)]
mod tests {
    use super::target_fits;

    #[test]
    fn render_targets_follow_device_dimensions() {
        assert!(target_fits(8192, 8192, 8192, 8192, [8192, 8192]));
        assert!(!target_fits(8193, 2, 8192, 8192, [16384, 16384]));
        assert!(!target_fits(4096, 2, 8192, 2048, [8192, 8192]));
        assert!(!target_fits(2, 4096, 8192, 8192, [8192, 2048]));
        assert!(!target_fits(0, 2, 8192, 8192, [8192, 8192]));
    }
}
