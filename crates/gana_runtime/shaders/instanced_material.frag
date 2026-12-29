#version 330 core
in vec3 world_position;
in vec3 world_normal;
in vec2 uv;
in vec2 local_xz;
flat in mat3 local_normal_model;
out vec4 color;
uniform int point_count;
uniform int spot_count;
uniform vec4 point_position[4];
uniform vec4 point_color[4];
uniform vec4 spot_position[4];
uniform vec4 spot_color[4];
uniform vec4 spot_direction[4];
uniform vec4 spot_cone[4];
uniform int cluster_enabled;
uniform vec3 cluster_origin;
uniform float cluster_cell_size;
uniform vec3 cluster_dimensions;
uniform usamplerBuffer cluster_offsets;
uniform usamplerBuffer cluster_indices;
uniform samplerBuffer cluster_points;
uniform samplerBuffer cluster_spots;
uniform vec3 eye_position;
uniform vec3 light_direction;
uniform vec3 light_color;
uniform vec3 ambient_color;
uniform vec3 sky_color;
uniform vec3 ground_color;
uniform float environment_reflection;
uniform float cloud_coverage;
uniform sampler2D reflection_clouds;
uniform sampler2D reflection_probe_atlas;
uniform int reflection_probe_enabled;
uniform vec3 reflection_probe_center;
uniform vec3 reflection_probe_extents;
uniform float reflection_probe_size;
uniform vec3 fog_color;
uniform vec3 fog_params;
uniform float surface_wetness;
uniform int water_surface;
uniform int water_scene_enabled;
uniform sampler2D water_scene_color;
uniform sampler2D water_scene_depth;
uniform vec4 water_viewport;
uniform vec4 water_projection;
uniform vec4 water_reflections;
uniform mat4 view_projection;
uniform int water_wave_count;
uniform vec4 water_waves[16];
uniform vec4 water_motion[16];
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
uniform sampler2D virtual_table;
uniform sampler2D virtual_normal_table;
uniform sampler2D virtual_mr_table;
uniform sampler2D virtual_emissive_table;
uniform sampler2D virtual_occlusion_table;
uniform vec3 virtual_sizes[5];
uniform vec3 virtual_settings[5];
uniform int virtual_mask;
uniform int has_base;
uniform int has_normal;
uniform int has_metallic_roughness;
uniform int has_emissive;
uniform int has_occlusion;
uniform int shadow_enabled;
uniform sampler2D shadow_map;
uniform mat4 shadow_clip;
uniform mat4 shadow_clip1;
uniform mat4 shadow_clip2;
uniform vec3 shadow_splits;
uniform int shadow_cascade_count;
const float PI = 3.14159265359;
vec3 safe_normal(vec3 value, vec3 fallback);

// Water reflection tracing begin
float water_view_distance(float depth, vec2 projection) {
    return projection.y / min(2.0 * depth - 1.0 + projection.x, -0.000001);
}

float water_ray_delta(sampler2D depth_map, vec2 uv, float inverse_w, vec2 projection) {
    float depth = texture(depth_map, uv).r;
    if (depth >= 0.999999) return -1000000.0;
    return 1.0 / max(inverse_w, 0.000001) - water_view_distance(depth, projection);
}

// Trace only opaque, on-screen geometry. Return confidence in alpha so the
// environment remains available at screen edges and on missed rays.
vec4 water_trace_reflection(vec4 start, vec4 end, vec2 viewport_size,
        vec2 projection, vec4 settings, sampler2D depth_map, sampler2D color_map, float roughness) {
    if (start.w <= 0.01) return vec4(0);
    if (end.w < 0.1) {
        float fraction = clamp((start.w - 0.1) / max(start.w - end.w, 0.0001), 0.0, 1.0);
        end = mix(start, end, fraction);
    }
    vec2 a = start.xy / start.w * 0.5 + 0.5;
    vec2 b = end.xy / end.w * 0.5 + 0.5;
    float pixels = length((b - a) * viewport_size);
    if (pixels < 2.0) return vec4(0);
    int count = max(4, int(min(pixels * 0.5, settings.w)));
    float previous = 0.0;
    for (int i = 1; i <= 24; ++i) {
        if (i > count) break;
        float t = float(i) / float(count);
        vec2 uv = mix(a, b, t);
        if (any(lessThanEqual(uv, vec2(0))) || any(greaterThanEqual(uv, vec2(1)))) break;
        float inverse_w = mix(1.0 / start.w, 1.0 / end.w, t);
        float delta = water_ray_delta(depth_map, uv, inverse_w, projection);
        if (delta >= 0.0) {
            float lo = previous, hi = t;
            for (int j = 0; j < 4; ++j) {
                float mid = (lo + hi) * 0.5;
                vec2 p = mix(a, b, mid);
                float w = mix(1.0 / start.w, 1.0 / end.w, mid);
                if (water_ray_delta(depth_map, p, w, projection) >= 0.0) hi = mid; else lo = mid;
            }
            vec2 hit = mix(a, b, hi);
            float hit_inverse_w = mix(1.0 / start.w, 1.0 / end.w, hi);
            float hit_delta = water_ray_delta(depth_map, hit, hit_inverse_w, projection);
            float tolerance = settings.z + 0.002 / max(hit_inverse_w, 0.000001);
            if (hit_delta >= 0.0 && hit_delta <= tolerance && hi > 0.001) {
                float edge = min(min(hit.x, hit.y), min(1.0 - hit.x, 1.0 - hit.y));
                float confidence = smoothstep(0.0, 0.08, edge) * (1.0 - smoothstep(0.7, 1.0, hi));
                vec2 border = 0.5 / viewport_size;
                vec2 radius = vec2(roughness * 2.5) / viewport_size;
                vec3 sample_color = texture(color_map, hit).rgb * 0.5;
                sample_color += texture(color_map, clamp(hit + radius, border, 1.0 - border)).rgb * 0.25;
                sample_color += texture(color_map, clamp(hit - radius, border, 1.0 - border)).rgb * 0.25;
                return vec4(sample_color, confidence);
            }
        }
        previous = t;
    }
    return vec4(0);
}
// Water reflection tracing end
// Resolve each bilinear tap independently so filtering crosses page boundaries.
vec4 virtual_texel(ivec2 p, int mip, sampler2D atlas, sampler2D table, vec3 info, vec3 settings) {
    int scale = 1 << mip;
    ivec2 size = (ivec2(info.xy) + scale - 1) / scale;
    p = ((p % size) + size) % size;
    int tile = int(info.z);
    int row = 0;
    for (int i = 0; i < mip; ++i) {
        int span = tile << i;
        row += (int(info.y) + span - 1) / span;
    }
    ivec2 page = p / tile;
    vec4 entry = texelFetch(table, ivec2(page.x, row + page.y), 0);
    ivec4 bytes = ivec4(round(entry * 255.0));
    if (bytes.a == 0 || bytes.b < mip) return vec4(1.0, 0.0, 1.0, 1.0);
    int slot = bytes.r + bytes.g * 256;
    ivec2 local = (p >> (bytes.b - mip)) % tile;
    int columns = int(settings.y);
    ivec2 origin = ivec2(slot % columns, slot / columns) * tile;
    return texelFetch(atlas, origin + local, 0);
}
vec4 virtual_bilinear(vec2 coord, int mip, sampler2D atlas, sampler2D table, vec3 info, vec3 settings) {
    vec2 p = fract(coord) * info.xy / exp2(float(mip)) - 0.5;
    ivec2 lo = ivec2(floor(p));
    vec2 f = fract(p);
    return mix(mix(virtual_texel(lo, mip, atlas, table, info, settings), virtual_texel(lo + ivec2(1, 0), mip, atlas, table, info, settings), f.x),
        mix(virtual_texel(lo + ivec2(0, 1), mip, atlas, table, info, settings), virtual_texel(lo + ivec2(1, 1), mip, atlas, table, info, settings), f.x), f.y);
}
vec4 virtual_sample(vec2 coord, sampler2D atlas, sampler2D table, vec3 info, vec3 settings) {
    vec2 dx = dFdx(coord) * info.xy, dy = dFdy(coord) * info.xy;
    // Eigenvalues of the texture-space footprint give its principal axes.
    float a = dx.x * dx.x + dy.x * dy.x;
    float b = dx.x * dx.y + dy.x * dy.y;
    float c = dx.y * dx.y + dy.y * dy.y;
    float major2 = 0.5 * (a + c + length(vec2(a - c, 2.0 * b)));
    float major = sqrt(max(major2, 0.0));
    float minor = abs(dx.x * dy.y - dx.y * dy.x) / max(major, 0.00001);
    vec2 axis = abs(b) > 0.00001 ? normalize(vec2(major2 - c, b))
        : (a >= c ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
    // Four cross-page taps bound the cost of manual atlas filtering.
    float width = max(max(minor, major / 4.0), 1.0);
    int taps = int(clamp(ceil(major / width), 1.0, 4.0));
    int root = int(settings.x);
    float lod = clamp(log2(width), 0.0, float(root));
    int lo = int(floor(lod)), hi = min(lo + 1, root);
    vec2 span = axis * major / info.xy;
    vec4 result = vec4(0.0);
    for (int i = 0; i < 4; ++i) {
        if (i >= taps) break;
        vec2 p = coord + (float(i) + 0.5 - 0.5 * float(taps)) * span / float(taps);
        vec4 sample_lo = virtual_bilinear(p, lo, atlas, table, info, settings);
        if (hi != lo && fract(lod) > 0.0) {
            sample_lo = mix(sample_lo, virtual_bilinear(p, hi, atlas, table, info, settings), fract(lod));
        }
        result += sample_lo;
    }
    return result / float(taps);
}
vec3 safe_normal(vec3 v, vec3 fallback) {
    float len = length(v);
    return len > 0.00001 ? v / len : fallback;
}
vec3 surface_normal(out float normal_variance) {
    normal_variance = 0.0;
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
    vec3 sample_normal = ((virtual_mask & 2) != 0 ? virtual_sample(uv, normal_map, virtual_normal_table, virtual_sizes[1], virtual_settings[1]) : texture(normal_map, uv)).xyz * 2.0 - 1.0;
    // Mip levels retain the length of the averaged normal. Short vectors
    // represent unresolved variation and should broaden the specular lobe.
    float normal_length = length(sample_normal);
    normal_variance = max(1.0 - normal_length, 0.0) / max(normal_length, 0.05)
        * normal_scale * normal_scale;
    if (normal_length < 0.01) return n;
    sample_normal /= normal_length;
    sample_normal.xy *= normal_scale;
    return safe_normal(mat3(tangent, bitangent, n) * sample_normal, n);
}
vec3 water_normal() {
    vec2 slope = vec2(0.0);
    for (int i = 0; i < water_wave_count; ++i) {
        vec4 wave = water_waves[i];
        float k = 6.28318530718 / wave.w;
        float phase = k * dot(local_xz, wave.xy) + water_motion[i].y;
        // Filter subpixel waves at grazing angles to prevent shimmering.
        float footprint = fwidth(phase);
        float weight = 1.0 - smoothstep(0.6, 3.0, footprint);
        slope += wave.xy * (wave.z * k * cos(phase) * weight);
    }
    return safe_normal(local_normal_model * vec3(-slope.x, 1.0, -slope.y), vec3(0, 1, 0));
}
// Keep these functions in sync with the shared sky shader.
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
vec3 water_environment(vec3 d) {
    vec3 sun = safe_normal(light_direction, vec3(0,1,0));
    float mu = clamp(dot(d, sun), 0.0, 1.0);
    vec3 sky = mix(ground_color, sky_color, pow(max(d.y, 0.0), 0.42));
    sky += vec3(1.0,0.70,0.36)*0.20*exp(-acos(mu)*4.0);
    if (d.y > 0.015 && cloud_coverage > 0.0) {
        vec2 p=d.xz/(d.y+0.12)*2.8;
        float field=cloudField(p);
        float threshold=mix(0.95,0.03,cloud_coverage);
        float density=smoothstep(threshold-0.085,threshold+0.085,field);
        density*=smoothstep(0.0,0.08,cloud_coverage)*smoothstep(0.015,0.19,d.y);
        vec2 lightStep=normalize(sun.xz+vec2(0.0001))*0.22;
        float illumination=clamp(0.52+(field-cloudField(p+lightStep))*5.0,0.0,1.0);
        float thickness=smoothstep(threshold-0.02,threshold+0.19,field);
        vec3 shade=mix(vec3(0.29,0.36,0.44),vec3(0.78,0.83,0.88),illumination);
        vec3 cloud=mix(vec3(0.98,0.98,0.96),shade,thickness*0.78);
        cloud+=vec3(1.0,0.75,0.43)*pow(mu,18.0)*(1.0-thickness*0.65)*0.45;
        sky=mix(sky,cloud,density*0.94);
    }
    return sky;
}
// Reflect the same directional cloud field as the sky on glossy surfaces.
// Broad lobes lose high-frequency detail as roughness increases.
vec3 specular_environment(vec3 d, float roughness, float metallic) {
    vec3 environment = mix(ground_color, sky_color, clamp(d.y * 0.5 + 0.5, 0.0, 1.0));
    float detail = (1.0 - smoothstep(0.15, 0.7, roughness)) * mix(0.15, 1.0, metallic);
    if (reflection_probe_enabled == 0 && environment_reflection > 0.0 && cloud_coverage > 0.0 && detail > 0.001 && d.y > 0.015) {
        float longitude = abs(d.x) + abs(d.z) > 0.00001 ? atan(d.z, d.x) : 0.0;
        vec2 coord = vec2(longitude / 6.28318530718 + 0.5, acos(clamp(d.y, -1.0, 1.0)) / 3.14159265359);
        coord.y = clamp(coord.y, 0.5 / 128.0, 1.0 - 0.5 / 128.0);
        float field = textureLod(reflection_clouds, coord, 0.0).r;
        float threshold = mix(0.95, 0.03, cloud_coverage);
        float density = smoothstep(threshold - 0.085, threshold + 0.085, field);
        density *= smoothstep(0.0, 0.08, cloud_coverage) * smoothstep(0.015, 0.19, d.y);
        vec3 sun = safe_normal(light_direction, vec3(0, 1, 0));
        float mu = clamp(dot(d, sun), 0.0, 1.0);
        float thickness = smoothstep(threshold - 0.02, threshold + 0.19, field);
        vec3 cloud = mix(vec3(0.98, 0.98, 0.96), vec3(0.38, 0.46, 0.55), thickness * 0.78);
        cloud += vec3(1.0, 0.75, 0.43) * pow(mu, 18.0) * (1.0 - thickness * 0.65) * 0.45;
        environment = mix(environment, cloud, density * detail * 0.94);
    }
    return environment;
}
// Match the six capture cameras in ReflectionProbeSettings. The atlas uses
// bottom-left GL coordinates and clamps each tap to its own face.
vec3 probe_sample(vec3 direction, float roughness) {
    vec3 a = abs(direction);
    vec2 p;
    int face;
    if (a.x >= a.y && a.x >= a.z) {
        face = direction.x >= 0.0 ? 0 : 1;
        p = vec2(direction.x >= 0.0 ? direction.z : -direction.z, direction.y) / max(a.x, 0.00001);
    } else if (a.y >= a.z) {
        face = direction.y >= 0.0 ? 2 : 3;
        p = vec2(direction.x, direction.y >= 0.0 ? direction.z : -direction.z) / max(a.y, 0.00001);
    } else {
        face = direction.z >= 0.0 ? 4 : 5;
        p = vec2(direction.z >= 0.0 ? -direction.x : direction.x, direction.y) / max(a.z, 0.00001);
    }
    vec2 uv = p * 0.5 + 0.5;
    vec2 tile = vec2(float(face % 3), float(face / 3));
    // Clamp each GGX level independently to avoid neighboring atlas tiles.
    float max_lod = floor(log2(reflection_probe_size));
    float lod = clamp(roughness * max_lod, 0.0, max_lod);
    float lo = floor(lod);
    float hi = min(lo + 1.0, max_lod);
    float lo_inset = 0.5 * exp2(lo) / reflection_probe_size;
    float hi_inset = 0.5 * exp2(hi) / reflection_probe_size;
    vec2 lo_uv = clamp(uv, vec2(lo_inset), vec2(1.0 - lo_inset));
    vec2 hi_uv = clamp(uv, vec2(hi_inset), vec2(1.0 - hi_inset));
    vec3 lower = textureLod(reflection_probe_atlas, (tile + lo_uv) / vec2(3.0, 2.0), lo).rgb;
    vec3 upper = textureLod(reflection_probe_atlas, (tile + hi_uv) / vec2(3.0, 2.0), hi).rgb;
    return mix(lower, upper, fract(lod));
}
vec3 local_reflection(vec3 fallback, vec3 direction, float roughness) {
    if (reflection_probe_enabled == 0 || environment_reflection <= 0.0) return fallback;
    vec3 relative = world_position - reflection_probe_center;
    vec3 margin = reflection_probe_extents - abs(relative);
    float edge = min(margin.x, min(margin.y, margin.z));
    if (edge <= 0.0) return fallback;
    vec3 distance_to_exit = vec3(1e8);
    for (int i = 0; i < 3; ++i) {
        if (abs(direction[i]) > 0.00001) {
            float boundary = direction[i] > 0.0 ? reflection_probe_extents[i] : -reflection_probe_extents[i];
            distance_to_exit[i] = (boundary - relative[i]) / direction[i];
        }
    }
    float distance = min(distance_to_exit.x, min(distance_to_exit.y, distance_to_exit.z));
    vec3 corrected = relative + direction * distance;
    float blend_width = max(min(reflection_probe_extents.x, min(reflection_probe_extents.y, reflection_probe_extents.z)) * 0.1, 0.0001);
    return mix(fallback, probe_sample(corrected, roughness), smoothstep(0.0, blend_width, edge));
}
// Filter unresolved normal variation into the microfacet distribution. The
// fourth power is GGX alpha squared, rather than perceptual roughness.
float filtered_roughness(vec3 n, float r, float normal_variance) {
    vec3 dx = dFdx(n), dy = dFdy(n);
    float variance = 0.5 * (dot(dx, dx) + dot(dy, dy)) + normal_variance;
    float alpha = r * r;
    return pow(clamp(alpha * alpha + min(2.0 * variance, 0.25), 0.000004100625, 1.0), 0.25);
}
vec3 direct_light(vec3 n, vec3 v, vec3 l, vec3 base, float r, float m, vec3 radiance) {
    float nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) return vec3(0);
    vec3 h = safe_normal(v + l, n);
    float nv = clamp(dot(n, v), 0.0001, 1.0);
    float nh = clamp(dot(n, h), 0.0, 1.0), vh = clamp(dot(v, h), 0.0, 1.0);
    float a = r * r, a2 = a * a;
    float d = max(1.0 - nh * nh, 0.0) + nh * nh * a2;
    float distribution = a2 / (PI * d * d);
    // Height-correlated Smith GGX visibility includes the 4 N.V N.L divisor.
    float gv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    float gl = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    float visibility = 0.5 / max(gv + gl, 0.000001);
    vec3 f0 = mix(vec3(water_surface != 0 ? 0.02 : 0.04), base, m);
    vec3 fresnel = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    vec3 specular = distribution * visibility * fresnel;
    vec3 diffuse = (1.0 - fresnel) * (1.0 - m) * base / PI;
    return (diffuse + specular) * radiance * nl;
}
vec3 local_light(vec4 position_radius, vec4 color_intensity, vec3 n, vec3 v, vec3 base, float r, float m, vec4 direction, vec4 cone, bool spot) {
    vec3 delta = position_radius.xyz - world_position;
    float distance_squared = dot(delta, delta);
    float distance = sqrt(distance_squared);
    if (distance >= position_radius.w) return vec3(0);
    vec3 l = safe_normal(delta, n);
    float ratio = distance / position_radius.w;
    float window = max(1.0 - pow(ratio, 4.0), 0.0);
    float attenuation = window * window / max(distance_squared, 0.01);
    if (spot) {
        float cosine = dot(safe_normal(direction.xyz, -n), -l);
        attenuation *= smoothstep(cone.y, cone.x, cosine);
    }
    return direct_light(n, v, l, base, r, m, color_intensity.rgb * color_intensity.w * attenuation);
}
bool clustered_lights(inout vec3 direct, vec3 n, vec3 v, vec3 base, float r, float m) {
    if (cluster_enabled == 0) return false;
    vec3 cell = floor((world_position - cluster_origin) / cluster_cell_size);
    if (any(lessThan(cell, vec3(0))) || any(greaterThanEqual(cell, cluster_dimensions))) return false;
    ivec3 coord = ivec3(cell), dims = ivec3(cluster_dimensions);
    int index = (coord.z * dims.y + coord.y) * dims.x + coord.x;
    uint start = texelFetch(cluster_offsets, index).r;
    uint end = texelFetch(cluster_offsets, index + 1).r;
    for (uint i = start; i < end; ++i) {
        uint key = texelFetch(cluster_indices, int(i)).r;
        bool spot = (key & 0x80000000u) != 0u;
        int offset = int(key & 0x7fffffffu) * 4;
        if (spot) {
            direct += local_light(texelFetch(cluster_spots, offset), texelFetch(cluster_spots, offset + 1),
                n, v, base, r, m, texelFetch(cluster_spots, offset + 2), texelFetch(cluster_spots, offset + 3), true);
        } else {
            direct += local_light(texelFetch(cluster_points, offset), texelFetch(cluster_points, offset + 1),
                n, v, base, r, m, vec4(0), vec4(0), false);
        }
    }
    return true;
}
float shadow_visibility(mat4 clip, int tile, vec3 n, vec3 l, vec3 world_dx, vec3 world_dy) {
    vec4 p = clip * vec4(world_position, 1.0);
    vec3 q = p.xyz / p.w * 0.5 + 0.5;
    // The projections are orthographic. Transform world derivatives separately
    // so neighboring pixels may safely select different cascades.
    vec3 dx = (clip * vec4(world_dx, 0.0)).xyz * 0.5;
    vec3 dy = (clip * vec4(world_dy, 0.0)).xyz * 0.5;
    float det = dx.x * dy.y - dx.y * dy.x;
    vec2 slope = abs(det) > 1e-12
        ? vec2(dx.z * dy.y - dx.y * dy.z, dx.x * dy.z - dx.z * dy.x) / det
        : vec2(0.0);
    if (any(lessThan(q, vec3(0))) || any(greaterThan(q, vec3(1)))) return 1.0;
    vec2 atlas_size = vec2(textureSize(shadow_map, 0));
    float tiles = float(shadow_cascade_count);
    vec2 size = vec2(atlas_size.x / tiles, atlas_size.y);
    vec2 texel = 1.0 / size;
    vec3 xrow = vec3(clip[0][0], clip[1][0], clip[2][0]);
    vec3 zrow = vec3(clip[0][2], clip[1][2], clip[2][2]);
    float depth_per_texel = length(zrow) / max(size.x * length(xrow), 0.000001);
    float bias = max(0.000002, depth_per_texel * (0.5 + 1.5 * (1.0 - clamp(dot(n, l), 0.0, 1.0))));
    float visible = 0.0;
    for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
            vec2 uv = clamp(q.xy + vec2(x, y) * texel, vec2(0.0), vec2(1.0) - texel * 0.5);
            vec2 center = (floor(uv * size) + 0.5) * texel;
            vec2 atlas_uv = (center + vec2(float(tile), 0.0)) / vec2(tiles, 1.0);
            float depth = texture(shadow_map, atlas_uv).r;
            float receiver = q.z + dot(slope, center - q.xy);
            visible += receiver - bias <= depth ? 1.0 : 0.0;
        }
    }
    float edge = min(min(q.x, 1.0 - q.x), min(q.y, 1.0 - q.y));
    return mix(1.0, visible / 9.0, smoothstep(0.0, 0.06, edge));
}
float directional_visibility(vec3 n, vec3 l) {
    if (shadow_enabled == 0) return 1.0;
    vec3 dx = dFdx(world_position), dy = dFdy(world_position);
    if (shadow_cascade_count < 2) return shadow_visibility(shadow_clip, 0, n, l, dx, dy);
    float distance_to_eye = length(world_position - eye_position);
    if (distance_to_eye >= shadow_splits.z) return 1.0;
    if (distance_to_eye < shadow_splits.x) {
        float a = shadow_visibility(shadow_clip, 0, n, l, dx, dy);
        float blend = smoothstep(shadow_splits.x * 0.9, shadow_splits.x, distance_to_eye);
        if (blend <= 0.0) return a;
        return mix(a, shadow_visibility(shadow_clip1, 1, n, l, dx, dy), blend);
    }
    if (distance_to_eye < shadow_splits.y) {
        float a = shadow_visibility(shadow_clip1, 1, n, l, dx, dy);
        float blend = smoothstep(shadow_splits.y * 0.9, shadow_splits.y, distance_to_eye);
        if (blend <= 0.0) return a;
        return mix(a, shadow_visibility(shadow_clip2, 2, n, l, dx, dy), blend);
    }
    float a = shadow_visibility(shadow_clip2, 2, n, l, dx, dy);
    return mix(a, 1.0, smoothstep(shadow_splits.z * 0.9, shadow_splits.z, distance_to_eye));
}
void main() {
    vec4 base = base_color * ((virtual_mask & 1) != 0 ? virtual_sample(uv, base_map, virtual_table, virtual_sizes[0], virtual_settings[0]) : (has_base != 0 ? texture(base_map, uv) : vec4(1)));
    if (base_color.a >= 1.0 && has_base != 0 && base.a < 0.5) discard;
    base.rgb *= mix(1.0, 0.62, surface_wetness);
    vec2 mr = has_metallic_roughness != 0 ? ((virtual_mask & 4) != 0 ? virtual_sample(uv, metallic_roughness_map, virtual_mr_table, virtual_sizes[2], virtual_settings[2]) : texture(metallic_roughness_map, uv)).gb : vec2(1);
    float r = clamp(roughness * mr.x * mix(1.0, 0.32, surface_wetness), 0.045, 1.0);
    float m = clamp(metallic * mr.y, 0.0, 1.0);
    float normal_variance = 0.0;
    vec3 n;
    if (water_surface != 0) n = water_normal();
    else n = surface_normal(normal_variance);
    r = filtered_roughness(n, r, normal_variance);
    vec3 v = safe_normal(eye_position - world_position, n);
    vec3 l = safe_normal(light_direction, n);
    vec3 direct = direct_light(n, v, l, base.rgb, r, m, light_color) * directional_visibility(n, l);
    if (!clustered_lights(direct, n, v, base.rgb, r, m)) {
        for (int i = 0; i < point_count; ++i) {
            direct += local_light(point_position[i], point_color[i], n, v, base.rgb, r, m, vec4(0), vec4(0), false);
        }
        for (int i = 0; i < spot_count; ++i) {
            direct += local_light(spot_position[i], spot_color[i], n, v, base.rgb, r, m, spot_direction[i], spot_cone[i], true);
        }
    }
    float nv = clamp(dot(n, v), 0.0001, 1.0);
    vec3 f0 = mix(vec3(water_surface != 0 ? 0.02 : 0.04), base.rgb, m);
    vec3 fresnel = f0 + (1.0 - f0) * pow(1.0 - nv, 5.0);
    float ao = has_occlusion != 0 ? mix(1.0, ((virtual_mask & 16) != 0 ? virtual_sample(uv, occlusion_map, virtual_occlusion_table, virtual_sizes[4], virtual_settings[4]) : texture(occlusion_map, uv)).r, occlusion_strength) : 1.0;
    vec3 emission = emissive * (has_emissive != 0 ? ((virtual_mask & 8) != 0 ? virtual_sample(uv, emissive_map, virtual_emissive_table, virtual_sizes[3], virtual_settings[3]) : texture(emissive_map, uv)).rgb : vec3(1));
    vec3 hemisphere = mix(ground_color, sky_color, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    vec3 reflected = reflect(-v, n);
    vec3 environment = water_surface != 0 && environment_reflection > 0.0
        ? water_environment(reflected) : specular_environment(reflected, r, m);
    environment = mix(environment, (sky_color + ground_color) * 0.5, r * r);
    environment = local_reflection(environment, reflected, r);
    vec3 indirect = (ambient_color * hemisphere * base.rgb * (1.0 - m)
        + environment * fresnel * environment_reflection) * ao;
    vec3 lit = direct + indirect + emission;
    if (fog_params.x > 0.0) {
        float start_height = eye_position.y - fog_params.y;
        float end_height = world_position.y - fog_params.y;
        float low_height = min(start_height, end_height);
        float dh = abs(end_height - start_height) * fog_params.z;
        float average = dh < 0.001 ? 1.0 - dh * 0.5 : (1.0 - exp(-min(dh, 80.0))) / dh;
        float optical = fog_params.x * length(world_position - eye_position)
            * exp(clamp(-fog_params.z * low_height, -50.0, 50.0)) * average;
        lit = mix(fog_color, lit, exp(-min(optical, 80.0)));
    }
    // Water transmits more of the scene when viewed head-on. Keep the authored
    // alpha as an upper bound for unusually transparent water materials.
    float opacity = water_surface != 0
        ? min(base.a, mix(0.48, 0.96, fresnel.r)) : base.a;
    if (water_surface != 0 && water_scene_enabled != 0) {
        vec2 size = water_viewport.zw;
        vec2 border = 0.5 / size;
        vec2 screen_uv = (gl_FragCoord.xy - water_viewport.xy) / size;
        vec3 right = normalize(vec3(view_projection[0][0], view_projection[1][0], view_projection[2][0]));
        vec3 up = normalize(vec3(view_projection[0][1], view_projection[1][1], view_projection[2][1]));
        vec3 perturbation = n - safe_normal(world_normal, n);
        vec2 slope = vec2(dot(perturbation, right), dot(perturbation, up));
        float surface_distance = 1.0 / max(gl_FragCoord.w, 0.000001);
        float original_depth = texture(water_scene_depth, clamp(screen_uv, border, 1.0 - border)).r;
        float original_distance = water_projection.y / min(2.0 * original_depth - 1.0 + water_projection.x, -0.000001);
        float thickness = max(original_distance - surface_distance, 0.0);
        vec2 displaced = clamp(screen_uv + slope * 8.0 * min(thickness, 1.0) / size, border, 1.0 - border);
        float scene_depth = texture(water_scene_depth, displaced).r;
        // Reject foreground samples to prevent silhouettes bleeding into water.
        if (scene_depth < gl_FragCoord.z - 0.00002) displaced = clamp(screen_uv, border, 1.0 - border);
        vec3 behind = texture(water_scene_color, displaced).rgb;
        vec3 transmission = exp(-vec3(0.18, 0.07, 0.035) * min(thickness, 1000.0));
        vec3 refracted = behind * transmission + base.rgb * (1.0 - transmission) * 0.6;
        float reflection_weight = clamp(fresnel.r + 0.12 * (1.0 - exp(-thickness)), 0.0, 1.0);
        vec3 water = mix(refracted, lit, reflection_weight);
        if (water_reflections.x > 0.0 && environment_reflection > 0.0 && fresnel.r > 0.025 && r < 0.65) {
            vec3 origin = world_position + reflected * 0.05 + safe_normal(world_normal, vec3(0, 1, 0)) * 0.025;
            vec4 reflection = water_trace_reflection(
                view_projection * vec4(origin, 1.0),
                view_projection * vec4(origin + reflected * water_reflections.y, 1.0),
                water_viewport.zw, water_projection.xy, water_reflections,
                water_scene_depth, water_scene_color, r);
            // Replace the environment contribution only where the trace hit.
            vec3 correction = (reflection.rgb - environment * environment_reflection)
                * fresnel * ao * reflection_weight;
            float gloss = 1.0 - smoothstep(0.25, 0.65, r);
            water = max(water + correction * reflection.a * water_reflections.x * gloss, vec3(0));
        }
        float shore = (1.0 - smoothstep(0.02, 0.25, thickness)) * clamp(length(slope) * 2.0 + 0.15, 0.0, 1.0);
        water = mix(water, vec3(0.72, 0.80, 0.76), shore * 0.35);
        color = vec4(water, base.a);
    } else {
        color = vec4(lit, opacity);
    }
}
