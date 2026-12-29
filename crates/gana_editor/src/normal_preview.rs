//! Optional compatibility-profile shader for the editor's normal map preview.
use crate::{native::*, shadows::Binding};
use gana_core::{Material, NormalTexture, SceneLighting};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
};

const VERTEX: &str = r#"
#version 330 compatibility
varying vec3 eye_pos;
varying vec3 eye_normal;
varying vec2 uv;
void main() {
    vec4 p = gl_ModelViewMatrix * gl_Vertex;
    eye_pos = p.xyz;
    eye_normal = gl_NormalMatrix * gl_Normal;
    uv = gl_MultiTexCoord0.xy;
    gl_Position = gl_ProjectionMatrix * p;
}
"#;
const INSTANCE_VERTEX: &str = r#"
#version 330 compatibility
attribute vec3 vertex_position;
attribute vec3 vertex_normal;
attribute vec2 vertex_uv;
attribute vec4 model0;
attribute vec4 model1;
attribute vec4 model2;
attribute vec4 model3;
attribute vec3 normal0;
attribute vec3 normal1;
attribute vec3 normal2;
varying vec3 eye_pos;
varying vec3 eye_normal;
varying vec2 uv;
void main() {
    mat4 model = mat4(model0, model1, model2, model3);
    mat3 normal_model = mat3(normal0, normal1, normal2);
    vec4 p = gl_ModelViewMatrix * model * vec4(vertex_position, 1.0);
    eye_pos = p.xyz;
    eye_normal = gl_NormalMatrix * normal_model * vertex_normal;
    uv = vertex_uv;
    gl_Position = gl_ProjectionMatrix * p;
}
"#;
const DEPTH_INSTANCE_VERTEX: &str = r#"
#version 330 compatibility
attribute vec3 vertex_position;
attribute vec2 vertex_uv;
attribute vec4 model0;
attribute vec4 model1;
attribute vec4 model2;
attribute vec4 model3;
varying vec2 uv;
void main() {
    mat4 model = mat4(model0, model1, model2, model3);
    uv = vertex_uv;
    gl_Position = gl_ProjectionMatrix * gl_ModelViewMatrix * model * vec4(vertex_position, 1.0);
}
"#;
const DEPTH_FRAGMENT: &str = r#"
#version 330 compatibility
uniform sampler2D base_map;
uniform float alpha_cutoff;
uniform vec4 base_color;
varying vec2 uv;
void main() {
    if (base_color.a < 1.0) discard;
    if (alpha_cutoff > 0.0 && texture2D(base_map, uv).a < alpha_cutoff) discard;
    gl_FragColor = vec4(1.0);
}
"#;
const VIRTUAL_SAMPLING: &str = include_str!("../../gana_runtime/shaders/virtual_sampling.glsl");

fn with_virtual_sampling(fragment: &str, depth: bool) -> String {
    let declarations = format!("\nuniform sampler2D virtual_tables[5];\nuniform vec3 virtual_sizes[5];\nuniform vec3 virtual_settings[5];\nuniform int virtual_mask;\n{VIRTUAL_SAMPLING}\n");
    let version_end = fragment
        .find("#version")
        .and_then(|start| fragment[start..].find('\n').map(|end| start + end + 1))
        .expect("shader version");
    let mut source = format!(
        "{}{}{}",
        &fragment[..version_end],
        declarations,
        &fragment[version_end..]
    );
    for (index, map) in [
        "base_map",
        "normal_map",
        "metallic_roughness_map",
        "emissive_map",
        "occlusion_map",
    ]
    .into_iter()
    .enumerate()
    {
        if depth && index != 0 {
            continue;
        }
        let ordinary = format!("texture2D({map}, uv)");
        let virtual_sample = format!("virtual_sample(uv, {map}, virtual_tables[{index}], virtual_sizes[{index}], virtual_settings[{index}])");
        source = source.replace(
            &ordinary,
            &format!(
                "((virtual_mask & {}) != 0 ? {virtual_sample} : {ordinary})",
                1 << index
            ),
        );
    }
    if !depth {
        // Both viewport and player trace the same captured depth representation.
        let runtime = gana_runtime::INSTANCED_MATERIAL_FRAGMENT;
        let start = runtime
            .find("// Water reflection tracing begin")
            .expect("water trace start");
        let end = runtime[start..]
            .find("// Water reflection tracing end")
            .expect("water trace end")
            + start;
        source = source.replace("// Water reflection shared functions", &runtime[start..end]);
        // Keep the atlas projection and filtering identical to the runtime.
        let runtime = include_str!("../../gana_runtime/shaders/instanced_material.frag");
        let start = runtime
            .find("// Match the six capture cameras")
            .expect("probe shader start");
        let end = runtime[start..]
            .find("vec3 direct_light(")
            .expect("probe shader end")
            + start;
        source = source.replace(
            "void main() {",
            &format!("{}\nvoid main() {{", &runtime[start..end]),
        );
        // Use the runtime's directional environment lookup in world space.
        let start = runtime
            .find("float hash(vec2 p)")
            .expect("cloud field start");
        let end = runtime[start..]
            .find("// Match the six capture cameras")
            .expect("cloud field end")
            + start;
        let environment = runtime[start..end]
            .replace("sky_color", "environment_sky")
            .replace("ground_color", "environment_ground")
            .replace("light_direction", "world_light_direction()");
        let helpers = format!(
            r#"
vec3 safe_normal(vec3 v, vec3 fallback) {{
    float len = length(v);
    return len > 0.00001 ? v / len : fallback;
}}
vec3 world_light_direction() {{
    return probe_right * light_direction.x + probe_up * light_direction.y + probe_back * light_direction.z;
}}
{environment}
"#
        );
        source = source.replace("void main() {", &format!("{helpers}void main() {{"));
    }
    source
}
const FRAGMENT: &str = r#"
#version 330 compatibility
uniform sampler2D base_map;
uniform sampler2D normal_map;
uniform sampler2D metallic_roughness_map;
uniform sampler2D emissive_map;
uniform sampler2D occlusion_map;
uniform int has_emissive_map;
uniform int has_occlusion_map;
uniform float occlusion_strength;
uniform int has_metallic_roughness;
uniform int has_base;
uniform float alpha_cutoff;
uniform int has_normal;
uniform vec4 base_color;
uniform vec3 emissive;
uniform int linear_output;
uniform int water_surface;
uniform sampler2D water_background;
uniform sampler2D water_depth;
uniform int water_refraction;
uniform int water_depth_debug;
uniform vec4 water_viewport;
uniform float water_distortion;
uniform vec4 water_reflections;
uniform float roughness;
uniform float metallic;
uniform float normal_scale;
uniform vec3 light_direction;
uniform float light_intensity;
uniform float ambient;
uniform float exposure;
uniform vec3 view_up;
uniform vec3 environment_sky;
uniform vec3 environment_ground;
uniform float environment_reflection;
uniform float cloud_coverage;
uniform sampler2D reflection_clouds;
uniform sampler2D reflection_probe_atlas;
uniform int reflection_probe_enabled;
uniform vec3 reflection_probe_center;
uniform vec3 reflection_probe_extents;
uniform float reflection_probe_size;
uniform vec3 probe_camera;
uniform vec3 probe_right;
uniform vec3 probe_up;
uniform vec3 probe_back;
vec3 world_position;
uniform vec3 fog_color;
uniform vec3 fog_params;
uniform float surface_wetness;
uniform int point_count;
uniform vec4 point_position[4];
uniform vec4 point_color[4];
uniform int spot_count;
uniform vec4 spot_position[4];
uniform vec4 spot_color[4];
uniform vec4 spot_direction[4];
uniform float spot_inner[4];
uniform sampler2D shadow_map;
uniform sampler2D shadow_map1;
uniform sampler2D shadow_map2;
uniform mat4 world_shadow;
uniform mat4 world_shadow1;
uniform mat4 world_shadow2;
uniform vec3 shadow_splits;
uniform vec3 shadow_bias_scales;
uniform int shadow_count;
uniform float shadow_texel;
uniform int has_shadow;
uniform int shadow_only;
varying vec3 eye_pos;
varying vec3 eye_normal;
varying vec2 uv;
float shadow_compare(sampler2D map, vec2 uv, vec3 p, vec2 gradient, float bias) {
    vec2 center = clamp(uv, vec2(shadow_texel * 0.5), vec2(1.0 - shadow_texel * 0.5));
    float depth = texture2D(map, center).r;
    float receiver = p.z + dot(gradient, center - p.xy) - bias;
    return receiver <= depth ? 1.0 : 0.0;
}
float sample_shadow(sampler2D map, mat4 matrix, float slope, float bias_scale, vec3 eye_dx, vec3 eye_dy) {
    vec3 p = (matrix * vec4(eye_pos, 1.0)).xyz;
    if (p.x < 0.0 || p.y < 0.0 || p.x > 1.0 || p.y > 1.0 || p.z <= 0.0 || p.z >= 1.0) return 1.0;
    vec3 dx = (matrix * vec4(eye_dx, 0.0)).xyz;
    vec3 dy = (matrix * vec4(eye_dy, 0.0)).xyz;
    float det = dx.x * dy.y - dx.y * dy.x;
    vec2 gradient = abs(det) > 1e-12
        ? vec2(dx.z * dy.y - dx.y * dy.z, dx.x * dy.z - dx.z * dy.x) / det
        : vec2(0.0);
    float bias = max(0.000002, bias_scale * (0.5 + 1.5 * (1.0 - clamp(slope, 0.0, 1.0))));
    // Match the runtime's nine nearest comparison taps and receiver plane.
    float visibility = 0.0;
    for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
            vec2 tap = clamp(p.xy + vec2(float(x), float(y)) * shadow_texel,
                             vec2(0.0), vec2(1.0) - shadow_texel * 0.5);
            vec2 center = (floor(tap / shadow_texel) + 0.5) * shadow_texel;
            visibility += shadow_compare(map, center, p, gradient, bias);
        }
    }
    visibility /= 9.0;
    // The fitted map can move across the scene as the camera moves.
    // Fade its outer border to prevent a hard shadow cutoff.
    float edge = min(min(p.x, 1.0 - p.x), min(p.y, 1.0 - p.y));
    return mix(1.0, visibility, smoothstep(0.0, 0.06, edge));
}
float visibility(float slope) {
    if (has_shadow == 0) return 1.0;
    vec3 eye_dx = dFdx(eye_pos), eye_dy = dFdy(eye_pos);
    float depth = length(eye_pos);
    if (shadow_count > 1 && depth >= shadow_splits.z) return 1.0;
    if (shadow_count < 2) return sample_shadow(shadow_map, world_shadow, slope, shadow_bias_scales.x, eye_dx, eye_dy);
    if (depth < shadow_splits.x * 0.9) return sample_shadow(shadow_map, world_shadow, slope, shadow_bias_scales.x, eye_dx, eye_dy);
    if (depth < shadow_splits.x) {
        return mix(sample_shadow(shadow_map, world_shadow, slope, shadow_bias_scales.x, eye_dx, eye_dy),
                   sample_shadow(shadow_map1, world_shadow1, slope, shadow_bias_scales.y, eye_dx, eye_dy),
                   smoothstep(shadow_splits.x * 0.9, shadow_splits.x, depth));
    }
    if (depth < shadow_splits.y * 0.9) return sample_shadow(shadow_map1, world_shadow1, slope, shadow_bias_scales.y, eye_dx, eye_dy);
    if (depth < shadow_splits.y) {
        return mix(sample_shadow(shadow_map1, world_shadow1, slope, shadow_bias_scales.y, eye_dx, eye_dy),
                   sample_shadow(shadow_map2, world_shadow2, slope, shadow_bias_scales.z, eye_dx, eye_dy),
                   smoothstep(shadow_splits.y * 0.9, shadow_splits.y, depth));
    }
    if (depth >= shadow_splits.z) return 1.0;
    return mix(sample_shadow(shadow_map2, world_shadow2, slope, shadow_bias_scales.z, eye_dx, eye_dy), 1.0,
               smoothstep(shadow_splits.z * 0.9, shadow_splits.z, depth));
}

// GGX distribution and height-correlated Smith visibility.
const float PI = 3.14159265;
vec3 linear_to_srgb(vec3 c) {
    c = max(c, vec3(0.0));
    return mix(12.92 * c, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
vec3 fresnel_schlick(float cosine, vec3 f0) {
    float f = pow(1.0 - clamp(cosine, 0.0, 1.0), 5.0);
    return f0 + (1.0 - f0) * f;
}
float ggx_distribution(float nh, float alpha2) {
    float d = nh * nh * (alpha2 - 1.0) + 1.0;
    return alpha2 / max(PI * d * d, 0.000000000001);
}
float smith_visibility(float nv, float nl, float alpha2) {
    float v = nl * sqrt(nv * nv * (1.0 - alpha2) + alpha2);
    float l = nv * sqrt(nl * nl * (1.0 - alpha2) + alpha2);
    return 0.5 / max(v + l, 0.000001);
}
vec3 direct_brdf(vec3 n, vec3 view, vec3 light, vec3 color, vec3 f0, float r, float m) {
    float nl = max(dot(n, light), 0.0);
    float nv = max(dot(n, view), 0.0);
    vec3 half_sum = light + view;
    if (nl <= 0.0 || nv <= 0.0 || dot(half_sum, half_sum) <= 0.000001) return vec3(0.0);
    vec3 h = normalize(half_sum);
    float nh = max(dot(n, h), 0.0);
    float vh = max(dot(view, h), 0.0);
    float alpha = r * r;
    float alpha2 = alpha * alpha;
    vec3 f = fresnel_schlick(vh, f0);
    vec3 specular = ggx_distribution(nh, alpha2) * smith_visibility(nv, nl, alpha2) * f;
    vec3 lambert = (1.0 - f) * (1.0 - m) * color / PI;
    return (lambert + specular) * nl;
}
// Water reflection shared functions
vec3 water_reflection(vec3 color, vec3 normal, float roughness_value) {
    if (water_reflections.x <= 0.0 || roughness_value >= 0.65 ||
        abs(gl_ProjectionMatrix[3][3]) > 0.01) return color;
    vec3 ray = reflect(normalize(eye_pos), normal);
    float fresnel = 0.02 + 0.98 * pow(clamp(1.0 - dot(normal, normalize(-eye_pos)), 0.0, 1.0), 5.0);
    if (fresnel <= 0.025) return color;
    vec3 origin = eye_pos + ray * 0.05 + normal * 0.025;
    vec4 hit = water_trace_reflection(
        gl_ProjectionMatrix * vec4(origin, 1.0),
        gl_ProjectionMatrix * vec4(origin + ray * water_reflections.y, 1.0),
        water_viewport.zw, vec2(gl_ProjectionMatrix[2][2], gl_ProjectionMatrix[3][2]),
        water_reflections, water_depth, water_background, roughness_value);
    float gloss = 1.0 - smoothstep(0.25, 0.65, roughness_value);
    return mix(color, hit.rgb, clamp(fresnel * hit.a * water_reflections.x * gloss, 0.0, 1.0));
}
vec4 water_composite(vec3 color, float alpha, vec3 normal, float roughness_value) {
    if (water_surface == 0 || water_refraction == 0 || alpha <= 0.0 || alpha >= 1.0 ||
        abs(gl_ProjectionMatrix[3][3]) > 0.01)
        return vec4(color, alpha);
    vec2 size = water_viewport.zw;
    vec2 uv = (gl_FragCoord.xy - water_viewport.xy) / size;
    vec2 border = 0.5 / size;
    vec2 displaced = clamp(uv + normal.xy * water_distortion / size, border, 1.0 - border);
    // Avoid pulling foreground geometry across the water silhouette.
    float sample_depth = texture2D(water_depth, displaced).r;
    bool rejected = sample_depth < gl_FragCoord.z - 0.00002;
    if (water_depth_debug != 0)
        return rejected ? vec4(1.0, 0.0, 0.0, 1.0) : vec4(0.0, 1.0, 0.0, 1.0);
    if (rejected)
        displaced = clamp(uv, border, 1.0 - border);
    vec3 background = texture2D(water_background, displaced).rgb;
    vec2 projection = vec2(gl_ProjectionMatrix[2][2], gl_ProjectionMatrix[3][2]);
    float depth = texture2D(water_depth, clamp(uv, border, 1.0 - border)).r;
    float surface_distance = 1.0 / max(gl_FragCoord.w, 0.000001);
    float thickness = max(water_view_distance(depth, projection) - surface_distance, 0.0);
    vec3 tint = linear_output != 0 ? base_color.rgb : linear_to_srgb(base_color.rgb);
    vec3 transmission = exp(-vec3(0.18, 0.07, 0.035) * min(thickness, 1000.0));
    background = background * transmission + tint * (1.0 - transmission) * 0.6;
    color = water_reflection(color, normal, roughness_value);
    vec3 water = mix(background, color, alpha);
    float slope = length(normal - normalize(eye_normal));
    float shore = (1.0 - smoothstep(0.02, 0.25, thickness)) * clamp(slope * 2.0 + 0.15, 0.0, 1.0);
    vec3 foam = linear_output != 0 ? vec3(0.72, 0.80, 0.76) : linear_to_srgb(vec3(0.72, 0.80, 0.76));
    return vec4(mix(water, foam, shore * 0.35), 1.0);
}
void main() {
    vec3 n = normalize(eye_normal);
    float normal_variance = 0.0;
    if (has_normal != 0) {
      vec3 px = dFdx(eye_pos), py = dFdy(eye_pos);
      vec2 ux = dFdx(uv), uy = dFdy(uv);
      float det = ux.x * uy.y - ux.y * uy.x;
      if (abs(det) > 0.000001) {
        vec3 t = (px * uy.y - py * ux.y) / det;
        t -= n * dot(n, t);
        if (length(t) > 0.000001) {
            t = normalize(t);
            vec3 b = normalize(cross(n, t));
            vec3 raw_b = (py * ux.x - px * uy.x) / det;
            if (dot(b, raw_b) < 0.0) b = -b;
            vec3 m = texture2D(normal_map, uv).xyz * 2.0 - 1.0;
            float normal_length = length(m);
            normal_variance = max(1.0 - normal_length, 0.0) / max(normal_length, 0.05)
                * normal_scale * normal_scale;
            if (normal_length >= 0.01) m /= normal_length;
            m.xy *= normal_scale;
            vec3 mapped = t * m.x + b * m.y + n * m.z;
            if (length(mapped) > 0.000001) n = normalize(mapped);
        }
      }
    }
    vec3 light = normalize(light_direction);
    vec3 view = normalize(-eye_pos);
    float diffuse = max(dot(n, light), 0.0);
    float shadow = visibility(diffuse);
    if (shadow_only != 0) {
        if (shadow >= 1.0) discard;
        float strength = min(light_intensity, 1.0) * (1.0 - ambient);
        gl_FragColor = vec4(0.0, 0.0, 0.0, (1.0 - shadow) * 0.8 * strength);
        return;
    }
    vec3 color = base_color.rgb;
    float alpha = base_color.a;
    if (has_base != 0) {
        vec4 sample_color = texture2D(base_map, uv);
        color *= sample_color.rgb;
        alpha *= sample_color.a;
    }
    if (alpha_cutoff > 0.0 && alpha < alpha_cutoff) discard;
    color *= mix(1.0, 0.62, surface_wetness);
    float r = roughness;
    float m = metallic;
    if (has_metallic_roughness != 0) {
        vec2 mr_sample = texture2D(metallic_roughness_map, uv).gb;
        r *= mr_sample.x;
        m *= mr_sample.y;
    }
    r = clamp(r, 0.045, 1.0);
    r = clamp(r * mix(1.0, 0.32, surface_wetness), 0.045, 1.0);
    vec3 normal_dx = dFdx(n), normal_dy = dFdy(n);
    float variance = 0.5 * (dot(normal_dx, normal_dx) + dot(normal_dy, normal_dy)) + normal_variance;
    float micro_alpha = r * r;
    r = pow(clamp(micro_alpha * micro_alpha + min(2.0 * variance, 0.25), 0.000004100625, 1.0), 0.25);
    m = clamp(m, 0.0, 1.0);
    vec3 f0 = water_surface != 0 ? vec3(0.02) : mix(vec3(0.04), color, m);
    float nv = max(dot(n, view), 0.0);
    if (water_surface != 0) {
        float fresnel = 0.02 + 0.98 * pow(clamp(1.0 - nv, 0.0, 1.0), 5.0);
        alpha += (1.0 - alpha) * fresnel * alpha;
    }
    vec3 direct = direct_brdf(n, view, light, color, f0, r, m) * light_intensity * shadow;
    for (int i = 0; i < 4; ++i) {
        if (i >= point_count) break;
        vec3 delta = point_position[i].xyz - eye_pos;
        float distance2 = dot(delta, delta);
        float radius = point_position[i].w;
        if (distance2 > 0.000001 && distance2 < radius * radius) {
            float ratio2 = distance2 / (radius * radius);
            float falloff = 1.0 - ratio2 * ratio2;
            float attenuation = falloff * falloff / max(distance2, 0.01);
            direct += direct_brdf(n, view, delta * inversesqrt(distance2), color, f0, r, m)
                * point_color[i].rgb * point_color[i].a * attenuation;
        }
    }
    for (int i = 0; i < 4; ++i) {
        if (i >= spot_count) break;
        vec3 delta = spot_position[i].xyz - eye_pos;
        float distance2 = dot(delta, delta);
        float radius = spot_position[i].w;
        if (distance2 > 0.000001 && distance2 < radius * radius) {
            vec3 l = delta * inversesqrt(distance2);
            float cone = dot(-l, spot_direction[i].xyz);
            float t = clamp((cone - spot_direction[i].w) / max(spot_inner[i] - spot_direction[i].w, 0.000001), 0.0, 1.0);
            float edge = t * t * (3.0 - 2.0 * t);
            float ratio2 = distance2 / (radius * radius);
            float falloff = 1.0 - ratio2 * ratio2;
            float attenuation = falloff * falloff / max(distance2, 0.01);
            direct += direct_brdf(n, view, l, color, f0, r, m)
                * spot_color[i].rgb * spot_color[i].a * attenuation * edge;
        }
    }
    // Analytic world-oriented environment. Rough surfaces average the reflection.
    vec3 up = normalize(view_up);
    vec3 ground = environment_ground;
    vec3 sky = environment_sky;
    vec3 irradiance = mix(ground, sky, clamp(dot(n, up) * 0.5 + 0.5, 0.0, 1.0));
    vec3 reflection = reflect(-view, n);
    world_position = probe_camera + probe_right * eye_pos.x + probe_up * eye_pos.y + probe_back * eye_pos.z;
    vec3 world_reflection = probe_right * reflection.x + probe_up * reflection.y + probe_back * reflection.z;
    vec3 reflected = water_surface != 0 && environment_reflection > 0.0
        ? water_environment(world_reflection) : specular_environment(world_reflection, r, m);
    reflected = mix(reflected, (ground + sky) * 0.5, r * r);
    reflected = local_reflection(reflected, world_reflection, r);
    vec3 indirect = ambient * color * (1.0 - m) * irradiance
        + environment_brdf(nv, r, f0) * reflected * environment_reflection;
    float occlusion = 1.0;
    if (has_occlusion_map != 0)
        occlusion = mix(1.0, texture2D(occlusion_map, uv).r, occlusion_strength);
    vec3 emission = emissive;
    if (has_emissive_map != 0) emission *= texture2D(emissive_map, uv).rgb;
    vec3 hdr = max(direct + indirect * occlusion + emission, vec3(0.0)) * exp2(exposure);
    if (fog_params.x > 0.0) {
        float start_height = -fog_params.y;
        float end_height = dot(eye_pos, view_up) - fog_params.y;
        float low_height = min(start_height, end_height);
        float dh = abs(end_height - start_height) * fog_params.z;
        float average = dh < 0.001 ? 1.0 - dh * 0.5 : (1.0 - exp(-min(dh, 80.0))) / dh;
        float optical = fog_params.x * length(eye_pos)
            * exp(clamp(-fog_params.z * low_height, -50.0, 50.0)) * average;
        hdr = mix(fog_color * exp2(exposure), hdr, exp(-min(optical, 80.0)));
    }
    if (linear_output != 0) {
        gl_FragColor = water_composite(hdr, alpha, n, r);
        return;
    }
    // Compress highlights above the knee while preserving their color ratios.
    float peak = max(hdr.r, max(hdr.g, hdr.b));
    if (peak > 0.8) {
        float mapped = 0.8 + 0.2 * (1.0 - exp(-(peak - 0.8) / 0.2));
        hdr *= mapped / peak;
    }
    gl_FragColor = water_composite(linear_to_srgb(clamp(hdr, 0.0, 1.0)), alpha, n, r);
}
"#;

type CreateShader = unsafe extern "system" fn(u32) -> u32;
type ShaderSource = unsafe extern "system" fn(u32, i32, *const *const u8, *const i32);
type CompileShader = unsafe extern "system" fn(u32);
type GetShaderiv = unsafe extern "system" fn(u32, u32, *mut i32);
type GetInfoLog = unsafe extern "system" fn(u32, i32, *mut i32, *mut u8);
type DeleteShader = unsafe extern "system" fn(u32);
type CreateProgram = unsafe extern "system" fn() -> u32;
type AttachShader = unsafe extern "system" fn(u32, u32);
type LinkProgram = unsafe extern "system" fn(u32);
type GetProgramiv = unsafe extern "system" fn(u32, u32, *mut i32);
type UseProgram = unsafe extern "system" fn(u32);
type DeleteProgram = unsafe extern "system" fn(u32);
type GetUniform = unsafe extern "system" fn(u32, *const u8) -> i32;
type Uniform1i = unsafe extern "system" fn(i32, i32);
type Uniform1f = unsafe extern "system" fn(i32, f32);
type Uniform4f = unsafe extern "system" fn(i32, f32, f32, f32, f32);
type Uniform3f = unsafe extern "system" fn(i32, f32, f32, f32);
type UniformMatrix = unsafe extern "system" fn(i32, i32, u8, *const f32);
type ActiveTexture = unsafe extern "system" fn(u32);

struct Api {
    use_program: UseProgram,
    delete_program: DeleteProgram,
    active_texture: ActiveTexture,
    uniform1i: Uniform1i,
    uniform1f: Uniform1f,
    uniform4f: Uniform4f,
    uniform3f: Uniform3f,
    program: u32,
    virtual_mask: i32,
    virtual_tables: [i32; 5],
    virtual_sizes: [i32; 5],
    virtual_settings: [i32; 5],
    base_map: i32,
    normal_map: i32,
    metallic_roughness_map: i32,
    emissive_map: i32,
    occlusion_map: i32,
    has_emissive_map: i32,
    has_occlusion_map: i32,
    occlusion_strength: i32,
    has_metallic_roughness: i32,
    has_base: i32,
    alpha_cutoff: i32,
    has_normal: i32,
    base_color: i32,
    emissive: i32,
    linear_output: i32,
    water_surface: i32,
    water_background: i32,
    water_depth: i32,
    water_refraction: i32,
    water_depth_debug: i32,
    water_viewport: i32,
    water_distortion: i32,
    water_reflections: i32,
    roughness: i32,
    metallic: i32,
    normal_scale: i32,
    light_direction: i32,
    light_intensity: i32,
    ambient: i32,
    exposure: i32,
    view_up: i32,
    environment_sky: i32,
    environment_ground: i32,
    environment_reflection: i32,
    cloud_coverage: i32,
    reflection_clouds: i32,
    probe_atlas: i32,
    probe_enabled: i32,
    probe_center: i32,
    probe_extents: i32,
    probe_size: i32,
    probe_camera: i32,
    probe_right: i32,
    probe_up: i32,
    probe_back: i32,
    last_probe: Option<ProbeView>,
    last_basis: Option<ViewBasis>,
    fog_color: i32,
    fog_params: i32,
    surface_wetness: i32,
    last_wetness: Option<f32>,
    point_count: i32,
    point_position: [i32; 4],
    point_color: [i32; 4],
    last_points: Option<PointBindings>,
    spot_count: i32,
    spot_position: [i32; 4],
    spot_color: [i32; 4],
    spot_direction: [i32; 4],
    spot_inner: [i32; 4],
    last_spots: Option<SpotBindings>,
    last_view_up: Option<[f32; 3]>,
    uniform_matrix: UniformMatrix,
    shadow_map: i32,
    shadow_texel: i32,
    has_shadow: i32,
    shadow_only: i32,
    world_shadow: [i32; 3],
    extra_shadow_maps: [i32; 2],
    shadow_splits: i32,
    shadow_bias_scales: i32,
    shadow_count: i32,
    last_shadow: Option<Binding>,
    last_light: Option<SceneLighting>,
    last_fog_params: Option<[f32; 3]>,
    last_material: Option<Material>,
}

unsafe fn initialize(instanced: bool, depth_only: bool) -> Option<Api> {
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
    let source = load!("glShaderSource", ShaderSource);
    let compile = load!("glCompileShader", CompileShader);
    let shader_iv = load!("glGetShaderiv", GetShaderiv);
    let shader_log = load!("glGetShaderInfoLog", GetInfoLog);
    let delete_shader = load!("glDeleteShader", DeleteShader);
    let create_program = load!("glCreateProgram", CreateProgram);
    let attach = load!("glAttachShader", AttachShader);
    type BindAttrib = unsafe extern "system" fn(u32, u32, *const u8);
    let bind_attrib = if instanced {
        Some(load!("glBindAttribLocation", BindAttrib))
    } else {
        None
    };
    let link = load!("glLinkProgram", LinkProgram);
    let program_iv = load!("glGetProgramiv", GetProgramiv);
    let program_log = load!("glGetProgramInfoLog", GetInfoLog);
    let use_program = load!("glUseProgram", UseProgram);
    let delete_program = load!("glDeleteProgram", DeleteProgram);
    let uniform = load!("glGetUniformLocation", GetUniform);
    let uniform1i = load!("glUniform1i", Uniform1i);
    let uniform1f = load!("glUniform1f", Uniform1f);
    let uniform4f = load!("glUniform4f", Uniform4f);
    let uniform3f = load!("glUniform3f", Uniform3f);
    let uniform_matrix = load!("glUniformMatrix4fv", UniformMatrix);
    let active_texture = load!("glActiveTexture", ActiveTexture);
    let vertex = if depth_only && instanced {
        DEPTH_INSTANCE_VERTEX
    } else if instanced {
        INSTANCE_VERTEX
    } else {
        VERTEX
    };
    let fragment = with_virtual_sampling(
        if depth_only { DEPTH_FRAGMENT } else { FRAGMENT },
        depth_only,
    );
    let fragment = fragment.as_str();
    let cache = crate::shader_binary::BinaryCache::new(vertex, fragment, instanced);
    let mut program = create_program();
    if program == 0 {
        return None;
    }
    let loaded = cache.as_ref().is_some_and(|c| c.load(program, program_iv));
    if !loaded {
        // A rejected binary may leave the program in an invalid state.
        delete_program(program);
        program = create_program();
        if program == 0 {
            return None;
        }
        if let Some(cache) = &cache {
            cache.hint(program);
        }
        let mut shaders = Vec::new();
        for (kind, text) in [(0x8b31, vertex), (0x8b30, fragment)] {
            let shader = create(kind);
            let ptr = text.as_ptr();
            let len = text.len() as i32;
            source(shader, 1, &ptr, &len);
            compile(shader);
            let mut ok = 0;
            shader_iv(shader, 0x8b81, &mut ok);
            if ok == 0 {
                log_error(shader_log, shader, "Normal preview shader");
                delete_shader(shader);
                for s in shaders {
                    delete_shader(s);
                }
                delete_program(program);
                return None;
            }
            shaders.push(shader);
        }
        for &s in &shaders {
            attach(program, s);
        }
        if let Some(bind) = bind_attrib {
            for (index, name) in [
                "vertex_position",
                "vertex_normal",
                "vertex_uv",
                "model0",
                "model1",
                "model2",
                "model3",
                "normal0",
                "normal1",
                "normal2",
            ]
            .iter()
            .enumerate()
            {
                let mut bytes = name.as_bytes().to_vec();
                bytes.push(0);
                bind(program, index as u32, bytes.as_ptr());
            }
        }
        link(program);
        for s in shaders {
            delete_shader(s);
        }
        let mut ok = 0;
        program_iv(program, 0x8b82, &mut ok);
        if ok == 0 {
            log_error(program_log, program, "Normal preview program");
            delete_program(program);
            return None;
        }
        if let Some(cache) = &cache {
            cache.save(program, program_iv);
        }
    }
    let loc = |name: &str| {
        let mut bytes = name.as_bytes().to_vec();
        bytes.push(0);
        uniform(program, bytes.as_ptr())
    };
    Some(Api {
        use_program,
        delete_program,
        active_texture,
        uniform1i,
        uniform1f,
        uniform4f,
        uniform3f,
        program,
        virtual_mask: loc("virtual_mask"),
        virtual_tables: std::array::from_fn(|i| loc(&format!("virtual_tables[{i}]"))),
        virtual_sizes: std::array::from_fn(|i| loc(&format!("virtual_sizes[{i}]"))),
        virtual_settings: std::array::from_fn(|i| loc(&format!("virtual_settings[{i}]"))),
        base_map: loc("base_map"),
        normal_map: loc("normal_map"),
        metallic_roughness_map: loc("metallic_roughness_map"),
        emissive_map: loc("emissive_map"),
        occlusion_map: loc("occlusion_map"),
        has_emissive_map: loc("has_emissive_map"),
        has_occlusion_map: loc("has_occlusion_map"),
        occlusion_strength: loc("occlusion_strength"),
        has_metallic_roughness: loc("has_metallic_roughness"),
        has_base: loc("has_base"),
        alpha_cutoff: loc("alpha_cutoff"),
        has_normal: loc("has_normal"),
        base_color: loc("base_color"),
        emissive: loc("emissive"),
        linear_output: loc("linear_output"),
        water_surface: loc("water_surface"),
        water_background: loc("water_background"),
        water_depth: loc("water_depth"),
        water_refraction: loc("water_refraction"),
        water_depth_debug: loc("water_depth_debug"),
        water_viewport: loc("water_viewport"),
        water_distortion: loc("water_distortion"),
        water_reflections: loc("water_reflections"),
        roughness: loc("roughness"),
        metallic: loc("metallic"),
        normal_scale: loc("normal_scale"),
        light_direction: loc("light_direction"),
        light_intensity: loc("light_intensity"),
        ambient: loc("ambient"),
        exposure: loc("exposure"),
        view_up: loc("view_up"),
        environment_sky: loc("environment_sky"),
        environment_ground: loc("environment_ground"),
        environment_reflection: loc("environment_reflection"),
        cloud_coverage: loc("cloud_coverage"),
        reflection_clouds: loc("reflection_clouds"),
        probe_atlas: loc("reflection_probe_atlas"),
        probe_enabled: loc("reflection_probe_enabled"),
        probe_center: loc("reflection_probe_center"),
        probe_extents: loc("reflection_probe_extents"),
        probe_size: loc("reflection_probe_size"),
        probe_camera: loc("probe_camera"),
        probe_right: loc("probe_right"),
        probe_up: loc("probe_up"),
        probe_back: loc("probe_back"),
        last_probe: None,
        last_basis: None,
        fog_color: loc("fog_color"),
        fog_params: loc("fog_params"),
        surface_wetness: loc("surface_wetness"),
        last_wetness: None,
        point_count: loc("point_count"),
        point_position: std::array::from_fn(|i| loc(&format!("point_position[{i}]"))),
        point_color: std::array::from_fn(|i| loc(&format!("point_color[{i}]"))),
        last_points: None,
        spot_count: loc("spot_count"),
        spot_position: std::array::from_fn(|i| loc(&format!("spot_position[{i}]"))),
        spot_color: std::array::from_fn(|i| loc(&format!("spot_color[{i}]"))),
        spot_direction: std::array::from_fn(|i| loc(&format!("spot_direction[{i}]"))),
        spot_inner: std::array::from_fn(|i| loc(&format!("spot_inner[{i}]"))),
        last_spots: None,
        last_view_up: None,
        uniform_matrix,
        shadow_map: loc("shadow_map"),
        shadow_texel: loc("shadow_texel"),
        has_shadow: loc("has_shadow"),
        shadow_only: loc("shadow_only"),
        world_shadow: [
            loc("world_shadow"),
            loc("world_shadow1"),
            loc("world_shadow2"),
        ],
        extra_shadow_maps: [loc("shadow_map1"), loc("shadow_map2")],
        shadow_splits: loc("shadow_splits"),
        shadow_bias_scales: loc("shadow_bias_scales"),
        shadow_count: loc("shadow_count"),
        last_shadow: None,
        last_light: None,
        last_fog_params: None,
        last_material: None,
    })
}

unsafe fn log_error(get_log: GetInfoLog, id: u32, label: &str) {
    let mut bytes = [0u8; 4096];
    let mut len = 0;
    get_log(id, bytes.len() as i32, &mut len, bytes.as_mut_ptr());
    let len = (len as usize).min(bytes.len());
    eprintln!("{label}: {}", String::from_utf8_lossy(&bytes[..len]));
}

thread_local! {
    static PROBE_VIEW: Cell<Option<ProbeView>> = const { Cell::new(None) };
    static VIEW_BASIS: Cell<ViewBasis> = const { Cell::new(ViewBasis { camera: [0.; 3], basis: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] }) };
    static CLOUDS: RefCell<Option<Option<gana_runtime::GlReflectionClouds>>> = const { RefCell::new(None) };
    static BOUND_PROBE: Cell<Option<u32>> = const { Cell::new(None) };
    static SPOTS: Cell<SpotBindings> = const { Cell::new(SpotBindings { count: 0, positions: [[0.; 4]; 4], colors: [[0.; 4]; 4], directions: [[0.; 4]; 4], inner: [0.; 4] }) };
    static POINTS: Cell<PointBindings> = const { Cell::new(PointBindings { count: 0, positions: [[0.; 4]; 4], colors: [[0.; 4]; 4] }) };
    static VIEW_UP: Cell<[f32; 3]> = const { Cell::new([0., 1., 0.]) };
    static CAMERA_HEIGHT: Cell<f32> = const { Cell::new(0.) };
    static SURFACE_WETNESS: Cell<f32> = const { Cell::new(0.) };
    static BOUND_SHADOWS: Cell<Option<[u32; 3]>> = const { Cell::new(None) };
    static FORCE_UPLOAD: Cell<bool> = const { Cell::new(false) };
    static API: RefCell<Option<Option<Api>>> = const { RefCell::new(None) };
    static INSTANCE_API: RefCell<Option<Option<Api>>> = const { RefCell::new(None) };
    static DEPTH_API: RefCell<Option<Option<Api>>> = const { RefCell::new(None) };
    static DEPTH_SINGLE_API: RefCell<Option<Option<Api>>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq)]
struct ViewBasis {
    camera: [f32; 3],
    basis: [[f32; 3]; 3],
}

#[derive(Clone, Copy, PartialEq)]
struct ProbeView {
    texture: u32,
    settings: gana_core::SceneReflectionProbe,
}

pub fn set_reflection_probe(
    probe: Option<(u32, gana_core::SceneReflectionProbe)>,
    camera: crate::math::Camera,
) {
    let (right, up, forward) = camera.basis();
    VIEW_BASIS.set(ViewBasis {
        camera: camera.position.array(),
        basis: [right.array(), up.array(), (forward * -1.).array()],
    });
    PROBE_VIEW.set(probe.map(|(texture, settings)| ProbeView { texture, settings }));
    BOUND_PROBE.set(None);
}

#[derive(Clone, Copy, PartialEq)]
struct PointBindings {
    count: usize,
    positions: [[f32; 4]; 4],
    colors: [[f32; 4]; 4],
}

#[derive(Clone, Copy, PartialEq)]
struct SpotBindings {
    count: usize,
    positions: [[f32; 4]; 4],
    colors: [[f32; 4]; 4],
    directions: [[f32; 4]; 4],
    inner: [f32; 4],
}

pub fn set_spot_lights(lights: &[gana_core::SpotLight], view: [f32; 16]) {
    let mut spots = SpotBindings {
        count: lights.len().min(4),
        positions: [[0.; 4]; 4],
        colors: [[0.; 4]; 4],
        directions: [[0.; 4]; 4],
        inner: [0.; 4],
    };
    for (i, light) in lights.iter().take(spots.count).enumerate() {
        let [x, y, z] = light.point.position;
        spots.positions[i] = [
            view[0] * x + view[4] * y + view[8] * z + view[12],
            view[1] * x + view[5] * y + view[9] * z + view[13],
            view[2] * x + view[6] * y + view[10] * z + view[14],
            light.point.radius,
        ];
        let [r, g, b] = light.point.color;
        spots.colors[i] = [r, g, b, light.point.intensity];
        let [x, y, z] = light.direction;
        let d = [
            view[0] * x + view[4] * y + view[8] * z,
            view[1] * x + view[5] * y + view[9] * z,
            view[2] * x + view[6] * y + view[10] * z,
        ];
        let length = d.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length > 1e-8 {
            spots.directions[i] = [
                d[0] / length,
                d[1] / length,
                d[2] / length,
                light.outer_angle.to_radians().cos(),
            ];
            spots.inner[i] = light.inner_angle.to_radians().cos();
        }
    }
    SPOTS.set(spots);
}

pub fn set_point_lights(lights: &[gana_core::PointLight], view: [f32; 16]) {
    let mut points = PointBindings {
        count: lights.len().min(4),
        positions: [[0.; 4]; 4],
        colors: [[0.; 4]; 4],
    };
    for (i, light) in lights.iter().take(points.count).enumerate() {
        let [x, y, z] = light.position;
        points.positions[i] = [
            view[0] * x + view[4] * y + view[8] * z + view[12],
            view[1] * x + view[5] * y + view[9] * z + view[13],
            view[2] * x + view[6] * y + view[10] * z + view[14],
            light.radius,
        ];
        let [r, g, b] = light.color;
        points.colors[i] = [r, g, b, light.intensity];
    }
    POINTS.set(points);
}

pub fn set_view_up(up: [f32; 3], camera_height: f32) {
    VIEW_UP.set(up);
    CAMERA_HEIGHT.set(camera_height);
}

pub fn set_surface_wetness(wetness: f32) {
    SURFACE_WETNESS.set(wetness);
}

pub fn force_uniform_upload(force: bool) {
    FORCE_UPLOAD.set(force);
}

pub fn invalidate_shadow_bindings() {
    BOUND_SHADOWS.set(None);
    for cell in [&API, &INSTANCE_API] {
        cell.with(|cell| {
            if let Some(Some(api)) = cell.borrow_mut().as_mut() {
                api.last_shadow = None;
            }
        });
    }
}

#[derive(Default)]
pub struct PreviewTextures {
    pub normal: Option<NormalTexture>,
    pub normal_id: Option<u32>,
    pub metallic_roughness_id: Option<u32>,
    pub emissive_id: Option<u32>,
    pub occlusion_id: Option<u32>,
    pub occlusion_strength: f32,
    pub has_base: bool,
}

/// Enable virtual channels after the material or depth program is bound.
pub fn set_virtual_maps(
    instanced: bool,
    depth: bool,
    maps: &[(
        gana_core::MaterialTextureChannel,
        gana_runtime::VirtualTextureInfo,
        u32,
    )],
) {
    let cell = match (instanced, depth) {
        (true, true) => &DEPTH_API,
        (false, true) => &DEPTH_SINGLE_API,
        (true, false) => &INSTANCE_API,
        (false, false) => &API,
    };
    cell.with(|cell| {
        let state = cell.borrow();
        let Some(Some(api)) = state.as_ref() else {
            return;
        };
        let mut mask = 0;
        unsafe {
            for &(channel, info, columns) in maps {
                let index = channel.index();
                let size = [info.width as f32, info.height as f32, info.tile as f32];
                let root = info
                    .width
                    .max(info.height)
                    .div_ceil(info.tile)
                    .next_power_of_two()
                    .trailing_zeros();
                (api.uniform3f)(api.virtual_sizes[index], size[0], size[1], size[2]);
                (api.uniform3f)(api.virtual_settings[index], root as f32, columns as f32, 0.);
                (api.uniform1i)(api.virtual_tables[index], 10 + index as i32);
                mask |= 1 << index;
                let flag = match channel {
                    gana_core::MaterialTextureChannel::BaseColor => api.has_base,
                    gana_core::MaterialTextureChannel::Normal => api.has_normal,
                    gana_core::MaterialTextureChannel::MetallicRoughness => {
                        api.has_metallic_roughness
                    }
                    gana_core::MaterialTextureChannel::Emissive => api.has_emissive_map,
                    gana_core::MaterialTextureChannel::Occlusion => api.has_occlusion_map,
                };
                (api.uniform1i)(flag, 1);
            }
            (api.uniform1i)(api.virtual_mask, mask);
        }
    });
}

pub fn enable(
    textures: PreviewTextures,
    material: Material,
    light: SceneLighting,
    shadow: Option<Binding>,
    shadow_only: bool,
) -> bool {
    enable_mode(textures, material, light, shadow, shadow_only, false)
}

pub fn enable_mode(
    textures: PreviewTextures,
    material: Material,
    light: SceneLighting,
    shadow: Option<Binding>,
    shadow_only: bool,
    instanced: bool,
) -> bool {
    let update = |cell: &RefCell<Option<Option<Api>>>| {
        let mut state = cell.borrow_mut();
        let api = state.get_or_insert_with(|| unsafe {
            let api = initialize(instanced, false);
            if api.is_none() {
                eprintln!("Normal map preview unavailable -- using the basic viewport preview");
            }
            api
        });
        let Some(api) = api else { return false };
        unsafe {
            (api.use_program)(api.program);
            let probe = PROBE_VIEW.get();
            (api.uniform1i)(api.probe_atlas, gana_runtime::REFLECTION_CLOUD_UNIT as i32);
            (api.uniform1i)(
                api.reflection_clouds,
                gana_runtime::REFLECTION_CLOUD_UNIT as i32,
            );
            (api.uniform1i)(api.probe_enabled, i32::from(probe.is_some()));
            let basis = VIEW_BASIS.get();
            if FORCE_UPLOAD.get() || api.last_basis != Some(basis) {
                for (location, value) in [
                    (api.probe_camera, basis.camera),
                    (api.probe_right, basis.basis[0]),
                    (api.probe_up, basis.basis[1]),
                    (api.probe_back, basis.basis[2]),
                ] {
                    (api.uniform3f)(location, value[0], value[1], value[2]);
                }
                api.last_basis = Some(basis);
            }
            let clouds_available = if probe.is_none() {
                CLOUDS.with(|cell| {
                    let mut clouds = cell.borrow_mut();
                    let clouds = clouds.get_or_insert_with(|| {
                        let result = crate::gl_api::apis().and_then(|(_, api)| {
                            gana_runtime::GlReflectionClouds::new(api.program.textures)
                        });
                        if let Err(error) = &result {
                            eprintln!("Reflection cloud lookup unavailable: {error}");
                        }
                        result.ok()
                    });
                    if let Some(clouds) = clouds {
                        if BOUND_PROBE.get() != Some(0) {
                            clouds.bind();
                            BOUND_PROBE.set(Some(0));
                        }
                        true
                    } else {
                        false
                    }
                })
            } else {
                false
            };
            (api.uniform1f)(
                api.cloud_coverage,
                if clouds_available {
                    light.cloud_coverage
                } else {
                    0.
                },
            );
            if let Some(probe) = probe {
                if BOUND_PROBE.get() != Some(probe.texture) {
                    (api.active_texture)(0x84c0 + gana_runtime::REFLECTION_CLOUD_UNIT);
                    glBindTexture(0x0de1, probe.texture);
                    (api.active_texture)(0x84c0);
                    BOUND_PROBE.set(Some(probe.texture));
                }
                if FORCE_UPLOAD.get() || api.last_probe != Some(probe) {
                    for (location, value) in [
                        (api.probe_center, probe.settings.center),
                        (api.probe_extents, probe.settings.half_extents),
                    ] {
                        (api.uniform3f)(location, value[0], value[1], value[2]);
                    }
                    (api.uniform1f)(
                        api.probe_size,
                        gana_runtime::ReflectionProbeSettings::from(probe.settings).filter_size()
                            as f32,
                    );
                    api.last_probe = Some(probe);
                }
            }
            (api.uniform1i)(api.virtual_mask, 0);
            (api.uniform1i)(api.linear_output, i32::from(crate::bloom::linear_output()));
            (api.uniform1i)(api.water_surface, 0);
            if let Some(id) = textures.normal_id {
                (api.active_texture)(0x84c1);
                glBindTexture(0x0de1, id);
                (api.active_texture)(0x84c0);
            }
            if let Some(id) = textures.metallic_roughness_id {
                (api.active_texture)(0x84c3);
                glBindTexture(0x0de1, id);
                (api.active_texture)(0x84c0);
            }
            (api.uniform1i)(api.metallic_roughness_map, 3);
            for (unit, id) in [(6, textures.emissive_id), (7, textures.occlusion_id)] {
                if let Some(id) = id {
                    (api.active_texture)(0x84c0 + unit);
                    glBindTexture(0x0de1, id);
                }
            }
            (api.active_texture)(0x84c0);
            (api.uniform1i)(api.emissive_map, 6);
            (api.uniform1i)(api.occlusion_map, 7);
            (api.uniform1i)(
                api.has_emissive_map,
                i32::from(textures.emissive_id.is_some()),
            );
            (api.uniform1i)(
                api.has_occlusion_map,
                i32::from(textures.occlusion_id.is_some()),
            );
            (api.uniform1f)(api.occlusion_strength, textures.occlusion_strength);
            (api.uniform1i)(
                api.has_metallic_roughness,
                i32::from(textures.metallic_roughness_id.is_some()),
            );
            (api.uniform1i)(api.base_map, 0);
            (api.uniform1i)(api.normal_map, 1);
            (api.uniform1i)(api.has_base, i32::from(textures.has_base));
            (api.uniform1f)(api.alpha_cutoff, 0.);
            (api.uniform1i)(api.has_normal, i32::from(textures.normal_id.is_some()));
            if FORCE_UPLOAD.get() || api.last_material != Some(material) {
                let [r, g, b, a] = material.base_color;
                (api.uniform4f)(api.base_color, r, g, b, a);
                let [r, g, b] = material.emissive;
                (api.uniform3f)(api.emissive, r, g, b);
                (api.uniform1f)(api.roughness, material.roughness);
                (api.uniform1f)(api.metallic, material.metallic);
                api.last_material = Some(material);
            }
            (api.uniform1f)(api.normal_scale, textures.normal.map_or(1., |n| n.scale));
            let points = POINTS.get();
            if FORCE_UPLOAD.get() || api.last_points != Some(points) {
                (api.uniform1i)(api.point_count, points.count as i32);
                for i in 0..points.count {
                    let [x, y, z, radius] = points.positions[i];
                    (api.uniform4f)(api.point_position[i], x, y, z, radius);
                    let [r, g, b, intensity] = points.colors[i];
                    (api.uniform4f)(api.point_color[i], r, g, b, intensity);
                }
                api.last_points = Some(points);
            }
            let spots = SPOTS.get();
            if FORCE_UPLOAD.get() || api.last_spots != Some(spots) {
                (api.uniform1i)(api.spot_count, spots.count as i32);
                for i in 0..spots.count {
                    let [x, y, z, radius] = spots.positions[i];
                    (api.uniform4f)(api.spot_position[i], x, y, z, radius);
                    let [r, g, b, intensity] = spots.colors[i];
                    (api.uniform4f)(api.spot_color[i], r, g, b, intensity);
                    let [x, y, z, outer] = spots.directions[i];
                    (api.uniform4f)(api.spot_direction[i], x, y, z, outer);
                    (api.uniform1f)(api.spot_inner[i], spots.inner[i]);
                }
                api.last_spots = Some(spots);
            }
            let up = VIEW_UP.get();
            let wetness = SURFACE_WETNESS.get();
            if FORCE_UPLOAD.get() || api.last_wetness != Some(wetness) {
                (api.uniform1f)(api.surface_wetness, wetness);
                api.last_wetness = Some(wetness);
            }
            let fog = light.fog;
            let fog_params = [
                fog.density,
                if fog.density > 0. {
                    fog.base_height - CAMERA_HEIGHT.get()
                } else {
                    0.
                },
                fog.falloff,
            ];
            if FORCE_UPLOAD.get() || api.last_fog_params != Some(fog_params) {
                (api.uniform3f)(api.fog_params, fog_params[0], fog_params[1], fog_params[2]);
                api.last_fog_params = Some(fog_params);
            }
            if FORCE_UPLOAD.get() || api.last_view_up != Some(up) {
                (api.uniform3f)(api.view_up, up[0], up[1], up[2]);
                api.last_view_up = Some(up);
            }
            if FORCE_UPLOAD.get() || api.last_light != Some(light) {
                let [x, y, z] = light.direction;
                (api.uniform3f)(api.light_direction, x, y, z);
                (api.uniform1f)(api.light_intensity, light.intensity);
                (api.uniform1f)(api.ambient, light.ambient);
                (api.uniform1f)(api.exposure, light.exposure);
                let env = light.environment;
                (api.uniform3f)(api.fog_color, fog.color[0], fog.color[1], fog.color[2]);
                (api.uniform3f)(api.environment_sky, env.sky[0], env.sky[1], env.sky[2]);
                (api.uniform3f)(
                    api.environment_ground,
                    env.ground[0],
                    env.ground[1],
                    env.ground[2],
                );
                (api.uniform1f)(api.environment_reflection, env.reflection);
                api.last_light = Some(light);
            }
            (api.uniform1i)(api.shadow_map, 2);
            (api.uniform1i)(api.has_shadow, i32::from(shadow.is_some()));
            (api.uniform1i)(api.shadow_only, i32::from(shadow_only));
            if let Some(shadow) = shadow {
                if FORCE_UPLOAD.get() || BOUND_SHADOWS.get() != Some(shadow.textures) {
                    for (i, unit) in [2u32, 4, 5].into_iter().enumerate() {
                        (api.active_texture)(0x84c0 + unit);
                        glBindTexture(0x0de1, shadow.textures[i]);
                    }
                    (api.active_texture)(0x84c0);
                    BOUND_SHADOWS.set(Some(shadow.textures));
                }
                if FORCE_UPLOAD.get() || api.last_shadow != Some(shadow) {
                    for i in 0..3 {
                        (api.uniform_matrix)(
                            api.world_shadow[i],
                            1,
                            0,
                            shadow.matrices[i].as_ptr(),
                        );
                    }
                    (api.uniform1i)(api.extra_shadow_maps[0], 4);
                    (api.uniform1i)(api.extra_shadow_maps[1], 5);
                    (api.uniform1i)(api.shadow_count, shadow.count);
                    let [x, y, z] = shadow.bias_scales;
                    (api.uniform3f)(api.shadow_bias_scales, x, y, z);
                    let [a, b, c] = shadow.splits;
                    (api.uniform3f)(api.shadow_splits, a, b, c);
                    (api.uniform1f)(api.shadow_texel, shadow.texel);
                    api.last_shadow = Some(shadow);
                }
            }
        }
        true
    };
    if instanced {
        INSTANCE_API.with(update)
    } else {
        API.with(update)
    }
}

pub fn water_surface_supported() -> bool {
    API.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|api| api.as_ref())
            .is_some_and(|api| api.water_surface >= 0)
    })
}

/// Set the water shading mode for the currently enabled non-instanced preview.
pub fn set_water_surface(capture: Option<crate::water_refraction::Capture>) {
    API.with(|cell| {
        if let Some(Some(api)) = cell.borrow().as_ref() {
            unsafe {
                (api.uniform1i)(api.water_surface, 1);
                (api.uniform1i)(api.water_refraction, i32::from(capture.is_some()));
                if let Some(capture) = capture {
                    (api.active_texture)(0x84c8);
                    glBindTexture(0x0de1, capture.texture);
                    (api.active_texture)(0x84c9);
                    glBindTexture(0x0de1, capture.depth);
                    (api.active_texture)(0x84c0);
                    (api.uniform1i)(api.water_background, 8);
                    (api.uniform1i)(api.water_depth, 9);
                    let [x, y, w, h] = capture.viewport;
                    (api.uniform4f)(api.water_viewport, x, y, w, h);
                    (api.uniform1f)(api.water_distortion, capture.distortion_pixels);
                    let reflection = capture.reflection;
                    (api.uniform4f)(
                        api.water_reflections,
                        reflection.strength(),
                        reflection.distance(),
                        reflection.thickness(),
                        f32::from(reflection.steps()),
                    );
                    (api.uniform1i)(api.water_depth_debug, i32::from(capture.depth_debug));
                }
            }
        }
    });
}

pub fn enable_depth_instances() -> bool {
    enable_depth(true)
}

fn enable_depth(instanced: bool) -> bool {
    let update = |cell: &RefCell<Option<Option<Api>>>| {
        let mut state = cell.borrow_mut();
        let Some(api) = state.get_or_insert_with(|| unsafe { initialize(instanced, true) }) else {
            return false;
        };
        unsafe {
            (api.use_program)(api.program);
            (api.uniform1i)(api.virtual_mask, 0);
            (api.uniform1i)(api.base_map, 0);
            (api.uniform1f)(api.alpha_cutoff, 0.);
        }
        true
    };
    if instanced {
        DEPTH_API.with(update)
    } else {
        DEPTH_SINGLE_API.with(update)
    }
}

pub fn enable_depth_single() -> bool {
    enable_depth(false)
}

/// Set the cutoff on the currently bound preview or depth program.
pub fn set_alpha_cutoff(instanced: bool, depth: bool, cutoff: f32) {
    let cell = match (instanced, depth) {
        (true, true) => &DEPTH_API,
        (false, true) => &DEPTH_SINGLE_API,
        (true, false) => &INSTANCE_API,
        (false, false) => &API,
    };
    cell.with(|cell| {
        if let Some(Some(api)) = cell.borrow().as_ref() {
            unsafe {
                (api.uniform1f)(api.alpha_cutoff, cutoff);
            }
        }
    });
}

/// Apply the source material's opacity to the directional depth program.
pub fn set_depth_opacity(instanced: bool, opacity: f32) {
    let cell = if instanced {
        &DEPTH_API
    } else {
        &DEPTH_SINGLE_API
    };
    cell.with(|cell| {
        if let Some(Some(api)) = cell.borrow().as_ref() {
            unsafe {
                (api.uniform4f)(api.base_color, 1., 1., 1., opacity);
            }
        }
    });
}

pub fn disable() {
    let get = |cell: &RefCell<Option<Option<Api>>>| {
        cell.borrow()
            .as_ref()
            .and_then(|api| api.as_ref().map(|api| api.use_program))
    };
    if let Some(use_program) = API
        .with(get)
        .or_else(|| INSTANCE_API.with(get))
        .or_else(|| DEPTH_API.with(get))
        .or_else(|| DEPTH_SINGLE_API.with(get))
    {
        unsafe {
            use_program(0);
        }
    }
}

pub fn ready() -> bool {
    API.with(|cell| matches!(&*cell.borrow(), Some(Some(_))))
}

pub fn shutdown() {
    let close = |cell: &RefCell<Option<Option<Api>>>| {
        if let Some(Some(api)) = cell.borrow_mut().take() {
            unsafe {
                (api.use_program)(0);
                (api.delete_program)(api.program);
            }
        }
    };
    API.with(close);
    INSTANCE_API.with(close);
    DEPTH_API.with(close);
    DEPTH_SINGLE_API.with(close);
    BOUND_SHADOWS.set(None);
    CLOUDS.with(|clouds| clouds.borrow_mut().take());
    BOUND_PROBE.set(None);
    FORCE_UPLOAD.set(false);
}

#[cfg(test)]
mod virtual_shader_tests {
    use super::*;

    #[test]
    fn editor_sampling_matches_runtime_and_preserves_color_space() {
        let runtime = include_str!("../../gana_runtime/shaders/instanced_material.frag");
        assert!(runtime
            .replace("\r\n", "\n")
            .contains(&VIRTUAL_SAMPLING.replace("\r\n", "\n")));
        let material = with_virtual_sampling(FRAGMENT, false);
        for index in 0..5 {
            assert!(material.contains(&format!("virtual_tables[{index}]")));
            assert!(material.contains(&format!("(virtual_mask & {})", 1 << index)));
        }
        assert!(material.contains("color *= sample_color.rgb;"));
        assert!(material.contains("virtual_sample(uv, emissive_map, virtual_tables[3], virtual_sizes[3], virtual_settings[3])"));
        assert!(!material.contains("srgb_to_linear"));
        let depth = with_virtual_sampling(DEPTH_FRAGMENT, true);
        assert!(depth.contains("virtual_sample(uv, base_map, virtual_tables[0]"));
        assert!(!depth.contains("virtual_sample(uv, normal_map"));
    }

    #[test]
    fn water_trace_uses_the_runtime_implementation() {
        let runtime = gana_runtime::INSTANCED_MATERIAL_FRAGMENT;
        let shared = runtime
            .split_once("// Water reflection tracing begin")
            .unwrap()
            .1
            .split_once("// Water reflection tracing end")
            .unwrap()
            .0;
        let editor = with_virtual_sampling(FRAGMENT, false);
        assert!(editor.contains(shared));
        assert!(editor.contains("water_view_distance(depth, projection)"));
        assert!(!with_virtual_sampling(DEPTH_FRAGMENT, true).contains(shared));
    }
}
