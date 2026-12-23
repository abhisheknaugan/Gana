#version 330 core
in vec3 world_position;
in vec3 world_normal;
in vec2 uv;
out vec4 color;
uniform vec3 eye_position;
uniform vec3 light_direction;
uniform vec3 light_color;
uniform vec3 ambient_color;
uniform vec3 sky_color;
uniform vec3 ground_color;
uniform float environment_reflection;
uniform vec4 base_color;
uniform vec3 emissive;
uniform float roughness;
uniform float metallic;
uniform float normal_scale;
uniform float occlusion_strength;
uniform sampler2D base_map;
uniform sampler2D normal_map;
uniform sampler2D metallic_roughness_map;
uniform sampler2D emissive_map;
uniform sampler2D occlusion_map;
uniform int has_base;
uniform int has_normal;
uniform int has_metallic_roughness;
uniform int has_emissive;
uniform int has_occlusion;
const float PI = 3.14159265359;
vec3 safe_normal(vec3 v, vec3 fallback) {
    float len = length(v);
    return len > 0.00001 ? v / len : fallback;
}
vec3 surface_normal() {
    vec3 n = safe_normal(world_normal, vec3(0, 1, 0));
    if (has_normal == 0) return n;
    vec3 dx = dFdx(world_position), dy = dFdy(world_position);
    vec2 tx = dFdx(uv), ty = dFdy(uv);
    float det = tx.x * ty.y - tx.y * ty.x;
    if (abs(det) < 0.000001) return n;
    vec3 tangent = (dx * ty.y - dy * tx.y) / det;
    tangent = safe_normal(tangent - n * dot(n, tangent), vec3(0));
    if (dot(tangent, tangent) < 0.5) return n;
    vec3 bitangent = safe_normal(cross(n, tangent), vec3(0)) * sign(det);
    vec3 sample_normal = texture(normal_map, uv).xyz * 2.0 - 1.0;
    sample_normal.xy *= normal_scale;
    return safe_normal(mat3(tangent, bitangent, n) * sample_normal, n);
}
void main() {
    vec4 base = base_color * (has_base != 0 ? texture(base_map, uv) : vec4(1));
    vec2 mr = has_metallic_roughness != 0 ? texture(metallic_roughness_map, uv).gb : vec2(1);
    float r = clamp(roughness * mr.x, 0.045, 1.0);
    float m = clamp(metallic * mr.y, 0.0, 1.0);
    vec3 n = surface_normal();
    vec3 v = safe_normal(eye_position - world_position, n);
    vec3 l = safe_normal(light_direction, n);
    vec3 h = safe_normal(v + l, n);
    float nv = max(dot(n, v), 0.0001), nl = max(dot(n, l), 0.0);
    float nh = max(dot(n, h), 0.0), vh = max(dot(v, h), 0.0);
    float a = r * r, a2 = a * a;
    float d = nh * nh * (a2 - 1.0) + 1.0;
    float distribution = a2 / max(PI * d * d, 0.000001);
    float k = (r + 1.0) * (r + 1.0) / 8.0;
    float geometry = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    vec3 f0 = mix(vec3(0.04), base.rgb, m);
    vec3 fresnel = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    vec3 specular = distribution * geometry * fresnel / max(4.0 * nv * nl, 0.0001);
    vec3 diffuse = (1.0 - fresnel) * (1.0 - m) * base.rgb / PI;
    float ao = has_occlusion != 0 ? mix(1.0, texture(occlusion_map, uv).r, occlusion_strength) : 1.0;
    vec3 emission = emissive * (has_emissive != 0 ? texture(emissive_map, uv).rgb : vec3(1));
    vec3 hemisphere = mix(ground_color, sky_color, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    vec3 reflected = reflect(-v, n);
    vec3 environment = mix(ground_color, sky_color, clamp(reflected.y * 0.5 + 0.5, 0.0, 1.0));
    environment = mix(environment, (sky_color + ground_color) * 0.5, r * r);
    vec3 indirect = ambient_color * (hemisphere * base.rgb * (1.0 - m)
        + environment * fresnel * environment_reflection) * ao;
    color = vec4((diffuse + specular) * light_color * nl + indirect + emission, base.a);
}
