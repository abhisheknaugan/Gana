// Texture-free subset of the runtime material shader for backend comparison.
struct Frame {
    view_projection: mat4x4<f32>,
    eye: vec4<f32>,
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    settings: vec4<f32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) base: vec4<f32>,
    @location(3) factors: vec2<f32>,
}
@vertex fn vs(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>,
    @location(2) base: vec4<f32>, @location(3) factors: vec2<f32>) -> VertexOutput {
    var out: VertexOutput;
    var clip = frame.view_projection * vec4<f32>(position, 1.0);
    // Gana's camera uses OpenGL clip depth. WebGPU uses zero to one.
    clip.z = (clip.z + clip.w) * 0.5;
    out.position = clip;
    out.world = position;
    out.normal = normal;
    out.base = base;
    out.factors = factors;
    return out;
}
@fragment fn fs(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let v = normalize(frame.eye.xyz - in.world);
    let l = normalize(frame.light_direction.xyz);
    let h = normalize(v + l);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 0.0001);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let r = clamp(in.factors.x, 0.045, 1.0);
    let m = clamp(in.factors.y, 0.0, 1.0);
    let a2 = r * r * r * r;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / max(3.14159265359 * d * d, 0.000001);
    let k = (r + 1.0) * (r + 1.0) / 8.0;
    let geometry = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), in.base.rgb, m);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let specular = distribution * geometry * fresnel / max(4.0 * nv * nl, 0.0001);
    let diffuse = (vec3<f32>(1.0) - fresnel) * (1.0 - m) * in.base.rgb / 3.14159265359;
    let direct = (diffuse + specular) * frame.light_color.rgb * nl;
    let view_fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - nv, 5.0);
    let hemisphere = mix(frame.ground.rgb, frame.sky.rgb, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let reflected = reflect(-v, n);
    var environment = mix(frame.ground.rgb, frame.sky.rgb, clamp(reflected.y * 0.5 + 0.5, 0.0, 1.0));
    environment = mix(environment, (frame.sky.rgb + frame.ground.rgb) * 0.5, r * r);
    let indirect = frame.ambient.rgb * (hemisphere * in.base.rgb * (1.0 - m)
        + environment * view_fresnel * frame.settings.x);
    return vec4<f32>(direct + indirect, in.base.a);
}
