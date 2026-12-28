// Material subset of the runtime shader for backend comparison.
struct Frame {
    view_projection: mat4x4<f32>,
    eye: vec4<f32>,
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    settings: vec4<f32>,
    shadow_clip: mat4x4<f32>,
    emission_occlusion: vec4<f32>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var base_map: texture_2d<f32>;
@group(0) @binding(2) var base_sampler: sampler;
@group(0) @binding(3) var shadow_map: texture_depth_2d;
@group(0) @binding(4) var normal_map: texture_2d<f32>;
@group(0) @binding(5) var metallic_roughness_map: texture_2d<f32>;
@group(0) @binding(6) var emissive_map: texture_2d<f32>;
@group(0) @binding(7) var occlusion_map: texture_2d<f32>;

fn mapped_normal(n: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, tx: vec2<f32>, ty: vec2<f32>, sample_value: vec3<f32>) -> vec3<f32> {
    let det = tx.x * ty.y - tx.y * ty.x;
    if (abs(det) < 0.000001) { return n; }
    let raw = (dx * ty.y - dy * tx.y) / det;
    let projected = raw - n * dot(n, raw);
    if (length(projected) < 0.00001) { return n; }
    let tangent = normalize(projected);
    // WebGPU framebuffer Y runs down, opposite to OpenGL's derivatives.
    let bitangent = normalize(cross(n, tangent)) * -sign(det);
    let s = sample_value * 2.0 - vec3<f32>(1.0);
    let result = tangent * s.x * frame.settings.w + bitangent * s.y * frame.settings.w + n * s.z;
    if (length(result) < 0.00001) { return n; }
    return normalize(result);
}

@vertex fn vs_shadow(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    var clip = frame.shadow_clip * vec4<f32>(position, 1.0);
    clip.z = (clip.z + clip.w) * 0.5;
    return clip;
}

fn shadow_visibility(q: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, n: vec3<f32>, l: vec3<f32>) -> f32 {
    if (frame.settings.y < 0.5) { return 1.0; }
    let det = dx.x * dy.y - dx.y * dy.x;
    var slope = vec2<f32>(0.0);
    if (abs(det) > 1e-12) {
        slope = vec2<f32>(dx.z * dy.y - dx.y * dy.z, dx.x * dy.z - dx.z * dy.x) / det;
    }
    if (any(q < vec3<f32>(0.0)) || any(q > vec3<f32>(1.0))) { return 1.0; }
    let bias = max(0.00035, 0.0015 * (1.0 - max(dot(n, l), 0.0)));
    let size = vec2<i32>(textureDimensions(shadow_map));
    var visible = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let uv = clamp(q.xy + vec2<f32>(f32(x), f32(y)) / vec2<f32>(size), vec2<f32>(0.0), vec2<f32>(1.0) - 0.5 / vec2<f32>(size));
            let center = (floor(uv * vec2<f32>(size)) + 0.5) / vec2<f32>(size);
            // The light matrix follows OpenGL's bottom-up texture coordinates.
            let pixel = clamp(vec2<i32>(floor(vec2<f32>(center.x, 1.0 - center.y) * vec2<f32>(size))), vec2<i32>(0), size - vec2<i32>(1));
            let depth = textureLoad(shadow_map, pixel, 0);
            let receiver = q.z + dot(slope, center - q.xy);
            visible += select(0.0, 1.0, receiver - bias <= depth);
        }
    }
    let edge = min(min(q.x, q.y), min(1.0 - q.x, 1.0 - q.y));
    return mix(1.0, visible / 9.0, smoothstep(0.0, 0.06, edge));
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) base: vec4<f32>,
    @location(3) factors: vec2<f32>,
    @location(4) uv: vec2<f32>,
}
@vertex fn vs(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>,
    @location(2) base: vec4<f32>, @location(3) factors: vec2<f32>, @location(4) uv: vec2<f32>) -> VertexOutput {
    var out: VertexOutput;
    var clip = frame.view_projection * vec4<f32>(position, 1.0);
    // Gana's camera uses OpenGL clip depth. WebGPU uses zero to one.
    clip.z = (clip.z + clip.w) * 0.5;
    out.position = clip;
    out.world = position;
    out.normal = normal;
    out.base = base;
    out.factors = factors;
    out.uv = uv;
    return out;
}
@fragment fn fs(in: VertexOutput) -> @location(0) vec4<f32> {
    let shadow_p = frame.shadow_clip * vec4<f32>(in.world, 1.0);
    let shadow_q = shadow_p.xyz / max(abs(shadow_p.w), 0.000001) * 0.5 + vec3<f32>(0.5);
    let shadow_dx = dpdx(shadow_q);
    let shadow_dy = dpdy(shadow_q);
    let world_dx = dpdx(in.world);
    let world_dy = dpdy(in.world);
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let base = in.base * textureSample(base_map, base_sampler, in.uv);
    let normal_sample = textureSample(normal_map, base_sampler, in.uv).xyz;
    let mr_sample = textureSample(metallic_roughness_map, base_sampler, in.uv).gb;
    let emission_sample = textureSample(emissive_map, base_sampler, in.uv).rgb;
    let occlusion_sample = textureSample(occlusion_map, base_sampler, in.uv).r;
    if (in.base.a >= 1.0 && base.a < 0.5) { discard; }
    let maps = u32(frame.settings.z);
    var n = normalize(in.normal);
    if ((maps & 1u) != 0u) {
        n = mapped_normal(n, world_dx, world_dy, uv_dx, uv_dy, normal_sample);
    }
    let v = normalize(frame.eye.xyz - in.world);
    let l = normalize(frame.light_direction.xyz);
    let h = normalize(v + l);
    let nl = max(dot(n, l), 0.0);
    let nv = max(dot(n, v), 0.0001);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let mr = select(vec2<f32>(1.0), mr_sample, (maps & 2u) != 0u);
    let r = clamp(in.factors.x * mr.x, 0.045, 1.0);
    let m = clamp(in.factors.y * mr.y, 0.0, 1.0);
    let a2 = r * r * r * r;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / max(3.14159265359 * d * d, 0.000001);
    let k = (r + 1.0) * (r + 1.0) / 8.0;
    let geometry = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), base.rgb, m);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let specular = distribution * geometry * fresnel / max(4.0 * nv * nl, 0.0001);
    let diffuse = (vec3<f32>(1.0) - fresnel) * (1.0 - m) * base.rgb / 3.14159265359;
    let direct = (diffuse + specular) * frame.light_color.rgb * nl * shadow_visibility(shadow_q, shadow_dx, shadow_dy, n, l);
    let view_fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - nv, 5.0);
    let hemisphere = mix(frame.ground.rgb, frame.sky.rgb, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let reflected = reflect(-v, n);
    var environment = mix(frame.ground.rgb, frame.sky.rgb, clamp(reflected.y * 0.5 + 0.5, 0.0, 1.0));
    environment = mix(environment, (frame.sky.rgb + frame.ground.rgb) * 0.5, r * r);
    let ao = select(1.0, mix(1.0, occlusion_sample, frame.emission_occlusion.w), (maps & 8u) != 0u);
    let emission = select(vec3<f32>(0.0), frame.emission_occlusion.rgb * emission_sample, (maps & 4u) != 0u);
    let indirect = frame.ambient.rgb * (hemisphere * base.rgb * (1.0 - m)
        + environment * view_fresnel * frame.settings.x) * ao;
    return vec4<f32>(direct + indirect + emission, base.a);
}
