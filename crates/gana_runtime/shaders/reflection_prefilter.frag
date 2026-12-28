#version 330 core
out vec4 color;
uniform sampler2D source_atlas;
uniform float source_size;
uniform float output_size;
uniform float roughness;

// The capture cameras use these face orientations. Sampling each direction
// independently lets the convolution cross atlas face boundaries.
vec3 face_direction(int face, vec2 p) {
    if (face == 0) return vec3(1.0, p.y, p.x);
    if (face == 1) return vec3(-1.0, p.y, -p.x);
    if (face == 2) return vec3(p.x, 1.0, p.y);
    if (face == 3) return vec3(p.x, -1.0, -p.y);
    if (face == 4) return vec3(-p.x, p.y, 1.0);
    return vec3(p.x, p.y, -1.0);
}

vec3 scene_sample(vec3 d) {
    vec3 a = abs(d);
    vec2 p;
    int face;
    if (a.x >= a.y && a.x >= a.z) {
        face = d.x >= 0.0 ? 0 : 1;
        p = vec2(d.x >= 0.0 ? d.z : -d.z, d.y) / max(a.x, 0.00001);
    } else if (a.y >= a.z) {
        face = d.y >= 0.0 ? 2 : 3;
        p = vec2(d.x, d.y >= 0.0 ? d.z : -d.z) / max(a.y, 0.00001);
    } else {
        face = d.z >= 0.0 ? 4 : 5;
        p = vec2(d.z >= 0.0 ? -d.x : d.x, d.y) / max(a.z, 0.00001);
    }
    float inset = 0.5 / source_size;
    vec2 uv = clamp(p * 0.5 + 0.5, vec2(inset), vec2(1.0 - inset));
    return textureLod(source_atlas, (vec2(float(face % 3), float(face / 3)) + uv) / vec2(3.0, 2.0), 0.0).rgb;
}

float radical_inverse(uint bits) {
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return float(bits) * 2.3283064365386963e-10;
}

void main() {
    ivec2 tile = ivec2(gl_FragCoord.xy / output_size);
    int face = tile.y * 3 + tile.x;
    vec2 p = fract(gl_FragCoord.xy / output_size) * 2.0 - 1.0;
    vec3 n = normalize(face_direction(face, p));
    if (roughness <= 0.0) {
        color = vec4(scene_sample(n), 1.0);
        return;
    }
    vec3 up = abs(n.y) < 0.999 ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
    vec3 tangent = normalize(cross(up, n));
    vec3 bitangent = cross(n, tangent);
    float a = roughness * roughness;
    float a2 = a * a;
    vec3 sum = vec3(0.0);
    float weight = 0.0;
    const uint samples = 64u;
    for (uint i = 0u; i < samples; ++i) {
        vec2 xi = vec2(float(i) / float(samples), radical_inverse(i));
        float phi = 6.28318530718 * xi.x;
        float cos_theta = sqrt((1.0 - xi.y) / max(1.0 + (a2 - 1.0) * xi.y, 0.000001));
        float sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
        vec3 h = normalize(tangent * (cos(phi) * sin_theta) + bitangent * (sin(phi) * sin_theta) + n * cos_theta);
        vec3 l = normalize(2.0 * dot(n, h) * h - n);
        float nl = max(dot(n, l), 0.0);
        if (nl > 0.0) {
            sum += scene_sample(l) * nl;
            weight += nl;
        }
    }
    color = vec4(sum / max(weight, 0.00001), 1.0);
}
