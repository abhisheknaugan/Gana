pub const SKY_VERTEX: &str = r#"#version 120
varying vec2 screen;
void main() {
    screen = gl_Vertex.xy;
    gl_Position = gl_Vertex;
}"#;

pub const SKY_FRAGMENT: &str = r#"#version 120
varying vec2 screen;
uniform vec3 rightDir, upDir, forwardDir, sunDir, skyColor, horizonColor;
uniform float aspect, tangent, exposure, linearOutput, cloudCoverage;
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
float cloudField(vec2 p) {
    vec2 warp=vec2(noise2(p*0.43+vec2(4.1,8.7)),noise2(p*0.43+vec2(19.2,2.4)))-0.5;
    p+=warp*0.85;
    return fbm(p*0.65)*0.78+fbm(p*2.0+vec2(17.2,3.4))*0.22;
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
        float field=cloudField(p);
        float threshold=mix(0.95,0.03,cloudCoverage);
        float density=smoothstep(threshold-0.085,threshold+0.085,field);
        density*=smoothstep(0.0,0.08,cloudCoverage);
        density*=smoothstep(0.015,0.19,d.y);
        vec2 lightStep=normalize(sunDir.xz+vec2(0.0001))*0.22;
        float towardLight=cloudField(p+lightStep);
        float illumination=clamp(0.52+(field-towardLight)*5.0,0.0,1.0);
        float thickness=smoothstep(threshold-0.02,threshold+0.19,field);
        vec3 shade=mix(vec3(0.29,0.36,0.44),vec3(0.78,0.83,0.88),illumination);
        vec3 cloud=mix(vec3(0.98,0.98,0.96),shade,thickness*0.78);
        cloud+=vec3(1.0,0.75,0.43)*pow(max(mu,0.0),18.0)*(1.0-thickness*0.65)*0.45;
        color=mix(color,cloud,density*0.94);
    }
    float disk=1.0-smoothstep(0.008,0.010,angle);
    color+=vec3(1.0,0.83,0.57)*(disk*2.5+0.30*exp(-angle*40.0));
    color*=exposure;
    if(linearOutput<0.5) {
        float peak=max(color.r,max(color.g,color.b));
        if(peak>0.8) {
            float mapped=0.8+0.2*(1.0-exp(-(peak-0.8)/0.2));
            color*=mapped/peak;
        }
        color=encode(clamp(color,0.0,1.0));
    }
    gl_FragColor=vec4(color,1.0);
}"#;

use crate::{gl_material_program::compile_gl_program, GlMaterialApi, RenderCamera};
use gana_core::SceneLighting;
use std::{marker::PhantomData, rc::Rc};

/// Shared procedural sky program for OpenGL compatibility contexts.
/// The caller supplies a clip-space quad and manages depth state.
/// The original GL context must remain current.
pub struct GlSkyProgram {
    api: GlMaterialApi,
    program: u32,
    vectors: [i32; 6],
    scalars: [i32; 5],
    _thread: PhantomData<Rc<()>>,
}

impl GlSkyProgram {
    /// # Safety
    /// The API must belong to the current context through destruction.
    pub unsafe fn new(api: GlMaterialApi) -> Result<Self, String> {
        let program = compile_gl_program(api, SKY_VERTEX, SKY_FRAGMENT)?;
        let vectors = [
            c"rightDir",
            c"upDir",
            c"forwardDir",
            c"sunDir",
            c"skyColor",
            c"horizonColor",
        ]
        .map(|name| unsafe { (api.uniform_location)(program, name.as_ptr().cast()) });
        let scalars = [
            c"aspect",
            c"tangent",
            c"exposure",
            c"linearOutput",
            c"cloudCoverage",
        ]
        .map(|name| unsafe { (api.uniform_location)(program, name.as_ptr().cast()) });
        let error = unsafe { (api.get_error)() };
        if error != 0 || vectors.iter().chain(&scalars).any(|&location| location < 0) {
            unsafe {
                (api.delete_program)(program);
            }
            return Err(format!(
                "Sky uniform initialization failed, OpenGL error 0x{error:04x}"
            ));
        }
        Ok(Self {
            api,
            program,
            vectors,
            scalars,
            _thread: PhantomData,
        })
    }

    /// Bind the sky for a clip-space quad. Output is linear when compositing
    /// into an HDR target, and sRGB encoded for a direct framebuffer.
    pub fn bind(&self, camera: RenderCamera, light: SceneLighting, linear: bool) {
        let [right, up, forward] = camera.basis();
        let [width, height] = camera.viewport();
        unsafe {
            (self.api.use_program)(self.program);
            for (location, value) in self.vectors.into_iter().zip([
                right,
                up,
                forward,
                light.direction,
                light.environment.sky,
                light.environment.ground,
            ]) {
                (self.api.uniform_3fv)(location, 1, value.as_ptr());
            }
            for (location, value) in self.scalars.into_iter().zip([
                width as f32 / height as f32,
                (camera.vertical_fov() * 0.5).tan(),
                light.exposure.exp2(),
                if linear { 1. } else { 0. },
                light.cloud_coverage,
            ]) {
                (self.api.uniform_1f)(location, value);
            }
        }
    }

    pub fn unbind(&self) {
        unsafe {
            (self.api.use_program)(0);
        }
    }
}

impl Drop for GlSkyProgram {
    fn drop(&mut self) {
        unsafe {
            (self.api.delete_program)(self.program);
        }
    }
}
