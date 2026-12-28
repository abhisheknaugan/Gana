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
    fog_color: vec4<f32>,
    fog_params: vec4<f32>,
    light_counts: vec4<f32>,
    point_position: array<vec4<f32>, 4>,
    point_color: array<vec4<f32>, 4>,
    spot_position: array<vec4<f32>, 4>,
    spot_color: array<vec4<f32>, 4>,
    spot_direction: array<vec4<f32>, 4>,
    spot_cone: array<vec4<f32>, 4>,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var base_map: texture_2d<f32>;
@group(0) @binding(2) var base_sampler: sampler;
@group(0) @binding(3) var shadow_map: texture_depth_2d;
@group(0) @binding(4) var normal_map: texture_2d<f32>;
@group(0) @binding(5) var metallic_roughness_map: texture_2d<f32>;
@group(0) @binding(6) var emissive_map: texture_2d<f32>;
@group(0) @binding(7) var occlusion_map: texture_2d<f32>;
@group(0) @binding(8) var reflection_clouds: texture_2d<f32>;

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

fn safe_normal(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len = length(v);
    if (len > 0.00001) { return v / len; }
    return fallback;
}

fn specular_environment(d: vec3<f32>, roughness: f32, metallic: f32) -> vec3<f32> {
    var environment = mix(frame.ground.rgb, frame.sky.rgb, clamp(d.y * 0.5 + 0.5, 0.0, 1.0));
    let detail = (1.0 - smoothstep(0.15, 0.7, roughness)) * mix(0.15, 1.0, metallic);
    let coverage = frame.fog_params.w;
    if (frame.settings.x > 0.0 && coverage > 0.0 && detail > 0.001 && d.y > 0.015) {
        var longitude = 0.0;
        if (abs(d.x) + abs(d.z) > 0.00001) { longitude = atan2(d.z, d.x); }
        let coord = vec2<f32>(longitude / 6.28318530718 + 0.5,
            clamp(acos(clamp(d.y, -1.0, 1.0)) / 3.14159265359, 0.5 / 128.0, 1.0 - 0.5 / 128.0));
        let field = textureSampleLevel(reflection_clouds, base_sampler, coord, 0.0).r;
        let threshold = mix(0.95, 0.03, coverage);
        var density = smoothstep(threshold - 0.085, threshold + 0.085, field);
        density *= smoothstep(0.0, 0.08, coverage) * smoothstep(0.015, 0.19, d.y);
        let sun = safe_normal(frame.light_direction.xyz, vec3<f32>(0, 1, 0));
        let mu = clamp(dot(d, sun), 0.0, 1.0);
        let thickness = smoothstep(threshold - 0.02, threshold + 0.19, field);
        var cloud = mix(vec3<f32>(0.98, 0.98, 0.96), vec3<f32>(0.38, 0.46, 0.55), thickness * 0.78);
        cloud += vec3<f32>(1.0, 0.75, 0.43) * pow(mu, 18.0) * (1.0 - thickness * 0.65) * 0.45;
        environment = mix(environment, cloud, density * detail * 0.94);
    }
    return environment;
}

fn direct_light(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, r: f32, m: f32, radiance: vec3<f32>) -> vec3<f32> {
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) { return vec3<f32>(0.0); }
    let h = safe_normal(v + l, n);
    let nv = max(dot(n, v), 0.0001);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a2 = r * r * r * r;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    let distribution = a2 / max(3.14159265359 * d * d, 0.000001);
    let k = (r + 1.0) * (r + 1.0) / 8.0;
    let geometry = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), base, m);
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let specular = distribution * geometry * fresnel / max(4.0 * nv * nl, 0.0001);
    let diffuse = (vec3<f32>(1.0) - fresnel) * (1.0 - m) * base / 3.14159265359;
    return (diffuse + specular) * radiance * nl;
}

fn local_light(world: vec3<f32>, position: vec4<f32>, color: vec4<f32>, n: vec3<f32>, v: vec3<f32>, base: vec3<f32>, r: f32, m: f32, direction: vec4<f32>, cone: vec4<f32>, spot: bool) -> vec3<f32> {
    let delta = position.xyz - world;
    let distance_squared = dot(delta, delta);
    let distance = sqrt(distance_squared);
    if (distance >= position.w) { return vec3<f32>(0.0); }
    let l = safe_normal(delta, n);
    let ratio = distance / position.w;
    let window = max(1.0 - pow(ratio, 4.0), 0.0);
    var attenuation = window * window / max(distance_squared, 0.01);
    if (spot) {
        let cosine = dot(safe_normal(direction.xyz, -n), -l);
        attenuation *= smoothstep(cone.y, cone.x, cosine);
    }
    return direct_light(n, v, l, base, r, m, color.rgb * color.w * attenuation);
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
    let nv = max(dot(n, v), 0.0001);
    let mr = select(vec2<f32>(1.0), mr_sample, (maps & 2u) != 0u);
    let r = clamp(in.factors.x * mr.x, 0.045, 1.0);
    let m = clamp(in.factors.y * mr.y, 0.0, 1.0);
    let f0 = mix(vec3<f32>(0.04), base.rgb, m);
    var direct = direct_light(n, v, l, base.rgb, r, m, frame.light_color.rgb)
        * shadow_visibility(shadow_q, shadow_dx, shadow_dy, n, l);
    for (var i = 0u; i < u32(frame.light_counts.x); i++) {
        direct += local_light(in.world, frame.point_position[i], frame.point_color[i], n, v, base.rgb, r, m, vec4<f32>(0.0), vec4<f32>(0.0), false);
    }
    for (var i = 0u; i < u32(frame.light_counts.y); i++) {
        direct += local_light(in.world, frame.spot_position[i], frame.spot_color[i], n, v, base.rgb, r, m, frame.spot_direction[i], frame.spot_cone[i], true);
    }
    let view_fresnel = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - nv, 5.0);
    let hemisphere = mix(frame.ground.rgb, frame.sky.rgb, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    let reflected = reflect(-v, n);
    var environment = specular_environment(reflected, r, m);
    environment = mix(environment, (frame.sky.rgb + frame.ground.rgb) * 0.5, r * r);
    let ao = select(1.0, mix(1.0, occlusion_sample, frame.emission_occlusion.w), (maps & 8u) != 0u);
    let emission = select(vec3<f32>(0.0), frame.emission_occlusion.rgb * emission_sample, (maps & 4u) != 0u);
    let indirect = (frame.ambient.rgb * hemisphere * base.rgb * (1.0 - m)
        + environment * view_fresnel * frame.settings.x) * ao;
    var lit = direct + indirect + emission;
    if (frame.fog_params.x > 0.0) {
        let start_height = frame.eye.y - frame.fog_params.y;
        let end_height = in.world.y - frame.fog_params.y;
        let low_height = min(start_height, end_height);
        let dh = abs(end_height - start_height) * frame.fog_params.z;
        var average = 1.0 - dh * 0.5;
        if (dh >= 0.001) { average = (1.0 - exp(-min(dh, 80.0))) / dh; }
        let optical = frame.fog_params.x * length(in.world - frame.eye.xyz)
            * exp(clamp(-frame.fog_params.z * low_height, -50.0, 50.0)) * average;
        lit = mix(frame.fog_color.rgb, lit, exp(-min(optical, 80.0)));
    }
    return vec4<f32>(lit, base.a);
}
