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
// Environment BRDF lookup begin
// Generated by tools/generate_environment_brdf.rs.
const uint environment_brdf_table[1024] = uint[1024](
0xf0bf0d91u, 0xe1000a7au, 0xe1a008fcu, 0xeb8a0d8fu, 0xe82415aau, 0xdee2204au, 0xd2ad2cf3u, 0xc4883b43u,
0xb50e4adau, 0xa49a5b55u, 0x93a26c54u, 0x82837d75u, 0x719e8e5du, 0x61499eb6u, 0x51ceae31u, 0x436fbc90u,
0x3662c99cu, 0x2accd533u, 0x20c1df3du, 0x1849e7b5u, 0x115ceea4u, 0x0be1f41fu, 0x07b7f849u, 0x04b4fb4cu,
0x02a5fd5bu, 0x0157fea9u, 0x0097ff69u, 0x0036ffcau, 0x000efff1u, 0x0002fffdu, 0x0000ffffu, 0x0000ffffu,
0xf0bf0d91u, 0xe1000a7au, 0xe1a008fcu, 0xeb8a0d8fu, 0xe82415aau, 0xdee2204au, 0xd2ad2cf3u, 0xc4883b43u,
0xb50e4adau, 0xa49a5b55u, 0x93a26c54u, 0x82837d75u, 0x719e8e5du, 0x61499eb6u, 0x51ceae31u, 0x436fbc90u,
0x3662c99cu, 0x2accd533u, 0x20c1df3du, 0x1849e7b5u, 0x115ceea4u, 0x0be1f41fu, 0x07b7f849u, 0x04b4fb4cu,
0x02a5fd5bu, 0x0157fea9u, 0x0097ff69u, 0x0036ffcau, 0x000efff1u, 0x0002fffdu, 0x0000ffffu, 0x0000ffffu,
0xe8d916d3u, 0xe073142eu, 0xd4b71010u, 0xdadb1172u, 0xdf1917f4u, 0xda5f21c8u, 0xd0362df9u, 0xc3173bfdu,
0xb41c4b5eu, 0xa3f95bb4u, 0x93346c97u, 0x82387da4u, 0x716f8e7fu, 0x61269ecau, 0x51b8ae3fu, 0x4361bc95u,
0x365bc99fu, 0x2ac8d533u, 0x20c2df3du, 0x184be7b4u, 0x115deea2u, 0x0be2f41cu, 0x07b9f846u, 0x04b5fb49u,
0x02a6fd58u, 0x0157fea6u, 0x0097ff67u, 0x0036ffcau, 0x000efff2u, 0x0002fffeu, 0x0000ffffu, 0x0000ffffu,
0xd81f2848u, 0xd4bc2662u, 0xcbca21abu, 0xc6161eaeu, 0xc78f20a1u, 0xc9062773u, 0xc53131d9u, 0xbc323ebcu,
0xafb24d5au, 0xa10d5d22u, 0x913a6d9eu, 0x80e27e5eu, 0x70808efbu, 0x60879f1cu, 0x514eae6du, 0x431ebcadu,
0x3634c9a5u, 0x2ab5d52fu, 0x20bbdf33u, 0x184be7a4u, 0x1163ee93u, 0x0be9f40du, 0x07bff836u, 0x04bbfb3eu,
0x02aafd4eu, 0x015bfe9fu, 0x0099ff65u, 0x0037ffc7u, 0x000ffff0u, 0x0002fff4u, 0x0000fff7u, 0x0000fffbu,
0xc5693b3fu, 0xc3c339dbu, 0xbeb935e5u, 0xb89b31a2u, 0xb4cd2ff2u, 0xb3da329au, 0xb29e39a3u, 0xae29442du,
0xa5cb5136u, 0x9a3c5fe6u, 0x8c876f96u, 0x7da17fbdu, 0x6e428fe5u, 0x5eff9faeu, 0x504baec0u, 0x4278bccfu,
0x35cec9a5u, 0x2a7dd518u, 0x209fdf09u, 0x1845e776u, 0x1166ee5eu, 0x0bf4f3dbu, 0x07ccf809u, 0x04c7fb15u,
0x02b4fd1bu, 0x0161fe70u, 0x009eff3fu, 0x003affa5u, 0x0010ffd1u, 0x0003ffe2u, 0x0000ffe7u, 0x0000ffebu,
0xb26e4e59u, 0xb17f4d51u, 0xae7f4a34u, 0xaa14462fu, 0xa5884307u, 0xa21d429cu, 0x9fa145fbu, 0x9c824d30u,
0x972c579cu, 0x8f006463u, 0x844972b4u, 0x77bb81ddu, 0x6a1e914cu, 0x5c24a08au, 0x4e5aaf32u, 0x4132bcf5u,
0x3503c995u, 0x2a06d4e1u, 0x2064debeu, 0x1830e71bu, 0x1169eddcu, 0x0c03f364u, 0x07dff79cu, 0x04d9fab5u,
0x02c4fcdbu, 0x016efe41u, 0x00a5ff0fu, 0x003eff7fu, 0x0012ffb7u, 0x0003ffc5u, 0x0000ffd1u, 0x0000ffd1u,
0xa00260d4u, 0x9f69600eu, 0x9d725da7u, 0x9a525a46u, 0x967756f1u, 0x928b5504u, 0x8ef755b6u, 0x8b6e59b3u,
0x871460fbu, 0x81136b17u, 0x790a7752u, 0x6f1884ebu, 0x63bd9335u, 0x5791a19du, 0x4b2cafaau, 0x3f0fbcfbu,
0x33a4c93bu, 0x2933d41cu, 0x1ff0dde3u, 0x17fee643u, 0x115fed30u, 0x0c0ef2beu, 0x07f6f709u, 0x04f2fa32u,
0x02dafc69u, 0x017efddbu, 0x00b0febau, 0x0044ff30u, 0x0015ff6bu, 0x0004ff84u, 0x0001ff94u, 0x0000ff9eu,
0x8ea07240u, 0x8e3371aau, 0x8cc86fcfu, 0x8a756d14u, 0x875d6a13u, 0x83c467acu, 0x7ffb66deu, 0x7c196879u,
0x77dd6ce6u, 0x72cb741eu, 0x6c747dc0u, 0x64a68932u, 0x5b7e95ccu, 0x5155a2e1u, 0x46a7afc8u, 0x3be7bc58u,
0x3187c853u, 0x27ddd338u, 0x1f2bdcddu, 0x179ae52du, 0x113cec1cu, 0x0c10f19fu, 0x080bf5fdu, 0x050df941u,
0x02f4fb91u, 0x0193fd24u, 0x00bffe1du, 0x004dfea8u, 0x0019fefcu, 0x0006ff22u, 0x0001ff31u, 0x0000ff46u,
0x7e8b825cu, 0x7e3681e8u, 0x7d1c8076u, 0x7b467e45u, 0x78bf7bb5u, 0x75a37955u, 0x721977d8u, 0x6e4177f4u,
0x6a197a35u, 0x65727ed8u, 0x600b85c8u, 0x59ad8eaau, 0x524498e4u, 0x49f3a41bu, 0x40ffb023u, 0x37c4bc07u,
0x2ea3c75eu, 0x25f4d1dau, 0x1dfddb32u, 0x16f1e35eu, 0x10edea54u, 0x0bfbeffdu, 0x0815f481u, 0x0528f7f3u,
0x0310fa64u, 0x01abfc19u, 0x00d0fd36u, 0x0058fddau, 0x001ffe3au, 0x0008fe7au, 0x0002fe9bu, 0x0000febcu,
0x6fe39108u, 0x6f9d90acu, 0x6eb38f86u, 0x6d2d8dbfu, 0x6b0d8b95u, 0x685f8964u, 0x653387a6u, 0x61a086e5u,
0x5db1879fu, 0x59608a28u, 0x548e8e96u, 0x4f1e94b7u, 0x48f49d08u, 0x4219a6bau, 0x3aacb120u, 0x32e8bbbbu,
0x2b13c614u, 0x237bcffbu, 0x1c60d90fu, 0x15fae11eu, 0x106be811u, 0x0bc7edd0u, 0x0810f26au, 0x0539f609u,
0x032bf8b0u, 0x01c4fa85u, 0x00e4fbccu, 0x0065fcabu, 0x0025fd2cu, 0x000bfd86u, 0x0003fdc1u, 0x0000fdebu,
0x62b19e3du, 0x62759df2u, 0x61ab9cffu, 0x605b9b84u, 0x5e8599a7u, 0x5c2d97a5u, 0x595d95d0u, 0x56209488u,
0x52839430u, 0x4e8a9515u, 0x4a30975au, 0x45699c1eu, 0x4025a27bu, 0x3a65aa1au, 0x3436b29au, 0x2dbabbb3u,
0x271ec506u, 0x2099ce14u, 0x1a66d69fu, 0x14b8de54u, 0x0fb1e51bu, 0x0b6ceae8u, 0x07f2efa4u, 0x053df357u,
0x033ef638u, 0x01dcf868u, 0x00f8f9e3u, 0x0072faf2u, 0x002dfb9eu, 0x000ffc1eu, 0x0004fc7au, 0x0000fcbcu,
0x56edaa03u, 0x56b7a9c3u, 0x5605a8f1u, 0x54dba7a5u, 0x533ca5f9u, 0x5128a415u, 0x4ea6a230u, 0x4bbea08cu,
0x48789f6du, 0x44de9f10u, 0x40f3a0bcu, 0x3cb4a3e5u, 0x3821a85au, 0x3339adfcu, 0x2e04b4c5u, 0x2891bc48u,
0x2301c438u, 0x1d7acc2fu, 0x1828d3e1u, 0x1334db21u, 0x0ec0e1a0u, 0x0ae7e73cu, 0x07b6ec0cu, 0x052ff00cu,
0x0348f327u, 0x01eef580u, 0x010af741u, 0x0080f88eu, 0x0035f97cu, 0x0012fa27u, 0x0005faa9u, 0x0001fb13u,
0x4c83b46eu, 0x4c53b433u, 0x4bb2b374u, 0x4aa6b241u, 0x4931b0adu, 0x4755aed2u, 0x4515acd5u, 0x4277aae2u,
0x3f85a928u, 0x3c47a8aau, 0x38c3a985u, 0x34feab56u, 0x30fbae35u, 0x2cbdb250u, 0x284ab761u, 0x23aebd4du,
0x1efdc3b4u, 0x1a52ca74u, 0x15cad133u, 0x1188d7a3u, 0x0da7dda8u, 0x0a3fe335u, 0x0760e7fbu, 0x050debeeu,
0x0345ef3au, 0x01f9f1dcu, 0x0118f3e9u, 0x008cf570u, 0x003df69fu, 0x0016f786u, 0x0006f83fu, 0x0001f8d2u,
0x435bbd96u, 0x432fbd5eu, 0x429cbca5u, 0x41a9bb78u, 0x4056b9e6u, 0x3ea7b800u, 0x3c9eb5ddu, 0x3a43b39du,
0x379cb1b6u, 0x34b3b13du, 0x318fb150u, 0x2e35b217u, 0x2aacb3e1u, 0x26fab694u, 0x2323ba31u, 0x1f33be81u,
0x1b38c387u, 0x1744c8eeu, 0x136ece80u, 0x0fcbd42fu, 0x0c73d9a8u, 0x097bdea8u, 0x06efe332u, 0x04d7e730u,
0x0333eaa6u, 0x01fbed69u, 0x0122efaeu, 0x0096f184u, 0x0045f2f2u, 0x001af41du, 0x0008f510u, 0x0001f5d8u,
0x3b59c598u, 0x3b31c55fu, 0x3aaac4a3u, 0x39cac36eu, 0x3894c1cbu, 0x370abfc6u, 0x3530bd6fu, 0x330ebad9u,
0x30abb96au, 0x2e0fb887u, 0x2b3fb7fau, 0x2845b81du, 0x2526b8f0u, 0x21e8ba8bu, 0x1e94bccbu, 0x1b31bfdcu,
0x17ccc379u, 0x146fc78du, 0x112dcc26u, 0x0e14d0ccu, 0x0b38d564u, 0x08a7d9ecu, 0x066cde2bu, 0x0490e1f0u,
0x0314e544u, 0x01f4e836u, 0x0126eaabu, 0x009eecb4u, 0x004bee64u, 0x001eefcfu, 0x0009f0feu, 0x0001f204u,
0x3460cc92u, 0x343acc55u, 0x33bdcb8eu, 0x32eeca45u, 0x31d0c881u, 0x3066c64cu, 0x2eb5c3afu, 0x2cc5c12eu,
0x2a9dbfd4u, 0x2843be8eu, 0x25c0bd9bu, 0x231abd2fu, 0x2056bd49u, 0x1d7dbddfu, 0x1a95bf28u, 0x17a8c0fdu,
0x14bcc360u, 0x11dcc674u, 0x0f16c9ceu, 0x0c73cd6eu, 0x0a02d142u, 0x07cdd519u, 0x05dfd8b9u, 0x043ddc3cu,
0x02eadf71u, 0x01e4e248u, 0x0124e4d5u, 0x00a1e705u, 0x004fe8e8u, 0x0021ea8fu, 0x000bebf9u, 0x0002ed39u,
0x2e51d2a0u, 0x2e2ed25eu, 0x2dbad185u, 0x2cf9d01du, 0x2bf0ce2bu, 0x2aa1cbb5u, 0x2913c8c3u, 0x274ec6acu,
0x255ac50du, 0x233cc372u, 0x20fcc23bu, 0x1e9dc14eu, 0x1c2ac0b6u, 0x19a7c09au, 0x171cc0f4u, 0x148ec1c6u,
0x1208c34fu, 0x0f91c534u, 0x0d32c783u, 0x0af2ca30u, 0x08dccd1fu, 0x06f8d01du, 0x054ed33du, 0x03e2d639u,
0x02b7d91bu, 0x01ccdbc9u, 0x011dde42u, 0x00a2e081u, 0x0052e282u, 0x0024e44eu, 0x000ce5ecu, 0x0002e761u,
0x2913d7deu, 0x28f2d795u, 0x2884d6a4u, 0x27d0d514u, 0x26d8d2e8u, 0x25a1d024u, 0x2433cceau, 0x2293cb22u,
0x20ccc932u, 0x1ee2c766u, 0x1cdbc5cfu, 0x1abdc472u, 0x188ec353u, 0x1655c291u, 0x1418c21du, 0x11dec250u,
0x0faec2d7u, 0x0d8cc3c7u, 0x0b82c52cu, 0x0995c6efu, 0x07cdc8ecu, 0x062ecb35u, 0x04c0cd90u, 0x0385d002u,
0x027fd26du, 0x01afd4d5u, 0x0110d717u, 0x009fd93du, 0x0053db3cu, 0x0025dd19u, 0x000dded5u, 0x0002e070u,
0x248adc66u, 0x246bdc15u, 0x2404db07u, 0x235ad946u, 0x2271d6d5u, 0x214ed3b5u, 0x1ffad0bcu, 0x1e7dceacu,
0x1cddcc71u, 0x1b20ca6du, 0x194bc883u, 0x1764c6aau, 0x1571c51eu, 0x1377c3b9u, 0x117ec2d5u, 0x0f8ac239u,
0x0da1c1f3u, 0x0bc8c21fu, 0x0a06c2afu, 0x085ec383u, 0x06d6c4bcu, 0x0573c62cu, 0x0439c7d1u, 0x0329c99bu,
0x0245cb83u, 0x018ecd73u, 0x0100cf66u, 0x0099d151u, 0x0052d32fu, 0x0026d4feu, 0x000ed6b9u, 0x0002d865u,
0x209fe050u, 0x2082dff5u, 0x2020dec5u, 0x1f7fdccdu, 0x1ea2da0cu, 0x1d92d684u, 0x1c55d3c8u, 0x1af5d167u,
0x1978cef4u, 0x17e2cc9fu, 0x1639ca53u, 0x1481c823u, 0x12c2c610u, 0x1100c44bu, 0x0f40c2cfu, 0x0d87c189u,
0x0bdbc0acu, 0x0a40c024u, 0x08b9bfdbu, 0x074bbffdu, 0x05fac05fu, 0x04c9c10au, 0x03bbc1f7u, 0x02d1c316u,
0x020bc45fu, 0x016bc5c8u, 0x00eec74au, 0x0091c8dbu, 0x0050ca75u, 0x0026cc13u, 0x000ecdb1u, 0x0003cf50u,
0x1d3fe3b0u, 0x1d22e349u, 0x1cc5e1f5u, 0x1c2bdfbdu, 0x1b59dca4u, 0x1a58d8aau, 0x1930d62au, 0x17e9d36du,
0x168bd0c5u, 0x1516ce1eu, 0x1393cb69u, 0x1206c8dbu, 0x1073c655u, 0x0ee0c432u, 0x0d51c221u, 0x0bccc064u,
0x0a53beefu, 0x08ebbdabu, 0x0797bccdu, 0x065bbc29u, 0x0538bbd5u, 0x0431bbc9u, 0x0348bbfbu, 0x027ebc6fu,
0x01d4bd0fu, 0x0148bde4u, 0x00dabee0u, 0x0087bffau, 0x004cc131u, 0x0025c280u, 0x000ec3deu, 0x0003c54du,
0x1a54e699u, 0x1a39e626u, 0x19dfe4a8u, 0x194be22cu, 0x1882deb1u, 0x178edaaeu, 0x1678d7f5u, 0x1548d4e3u,
0x1403d1efu, 0x12adceedu, 0x114bcbe6u, 0x0fe1c8ddu, 0x0e76c617u, 0x0d0cc36du, 0x0ba8c0edu, 0x0a4ebeb1u,
0x0902bc9du, 0x07c5badeu, 0x069cb953u, 0x0589b810u, 0x048db711u, 0x03aab656u, 0x02e1b5dfu, 0x0233b59fu,
0x01a0b59du, 0x0126b5d2u, 0x00c6b638u, 0x007db6cau, 0x0048b786u, 0x0024b866u, 0x000eb966u, 0x0003ba84u,
0x17d1e91bu, 0x17b6e89bu, 0x175fe6f0u, 0x16cfe429u, 0x160ee045u, 0x1525dc53u, 0x141fd93cu, 0x1303d5ecu,
0x11d4d29eu, 0x1098cf2au, 0x0f53cbc9u, 0x0e09c85bu, 0x0cbfc535u, 0x0b79c210u, 0x0a39bf2au, 0x0905bc70u,
0x07deb9e6u, 0x06c7b797u, 0x05c3b581u, 0x04d3b3a7u, 0x03f7b20cu, 0x0333b0b1u, 0x0285af91u, 0x01efaeaeu,
0x016fae09u, 0x0106ad9eu, 0x00b2ad66u, 0x0072ad65u, 0x0042ad93u, 0x0022adf0u, 0x000eae78u, 0x0003af27u,
0x15a5eb45u, 0x158beab6u, 0x1535e8dcu, 0x14a9e5c4u, 0x13eee16eu, 0x130fdd8du, 0x1217da0fu, 0x110cd67bu,
0x0ff1d2ccu, 0x0ecccefcu, 0x0d9fcb1fu, 0x0c71c773u, 0x0b44c3ceu, 0x0a1dc04au, 0x08fdbcf7u, 0x07e9b9bau,
0x06e3b6c0u, 0x05edb3efu, 0x0507b152u, 0x0434aef0u, 0x0375acc3u, 0x02caaad0u, 0x0234a91au, 0x01b2a79cu,
0x0144a65bu, 0x00e8a54fu, 0x009fa47cu, 0x0067a3e2u, 0x003da37au, 0x0020a346u, 0x000da342u, 0x0003a36eu,
0x13c5ed24u, 0x13abec85u, 0x1357ea77u, 0x12cde70au, 0x1217e23cu, 0x1140de6au, 0x1054da8au, 0x0f58d69eu,
0x0e4ed288u, 0x0d3cce5du, 0x0c26ca12u, 0x0b10c608u, 0x09fdc1f1u, 0x08f0be0fu, 0x07edba3fu, 0x06f5b6a7u,
0x060ab32eu, 0x052fafe3u, 0x0465acd2u, 0x03aba9e8u, 0x0304a737u, 0x026fa4bfu, 0x01eca279u, 0x017ca06cu,
0x011c9e94u, 0x00cd9cf3u, 0x008e9b8au, 0x005c9a55u, 0x00389957u, 0x001e988eu, 0x000d97f6u, 0x00039790u,
0x1226eec1u, 0x120cee12u, 0x11b8ebceu, 0x1130e805u, 0x107ee2b9u, 0x0faedef4u, 0x0ecddabcu, 0x0dddd678u,
0x0ce3d1f0u, 0x0be2cd56u, 0x0adfc8c1u, 0x09dec43bu, 0x08e2bfc3u, 0x07ecbb73u, 0x0701b736u, 0x0621b32bu,
0x054faf41u, 0x048cab8au, 0x03d8a7fcu, 0x0335a4a0u, 0x02a2a175u, 0x02209e7au, 0x01ae9bb5u, 0x014c991fu,
0x00f996c1u, 0x00b59493u, 0x007d929du, 0x005290d9u, 0x00328f47u, 0x001b8de9u, 0x000c8cbdu, 0x00038bc3u,
0x10bef027u, 0x10a5ef67u, 0x1051ece9u, 0x0fc9e8c0u, 0x0f1ae345u, 0x0e51df36u, 0x0d79daaeu, 0x0c93d600u,
0x0ba6d111u, 0x0ab5cbfdu, 0x09c3c711u, 0x08d4c20fu, 0x07ebbd3eu, 0x070bb874u, 0x0635b3deu, 0x056aaf61u,
0x04adab0eu, 0x03ffa6e3u, 0x035fa2ecu, 0x02ce9f1du, 0x024d9b7du, 0x01db980eu, 0x017794d0u, 0x012291c4u,
0x00da8ee8u, 0x009f8c3cu, 0x006f89c2u, 0x0049877au, 0x002d8560u, 0x00198378u, 0x000b81c1u, 0x00038037u,
0x0f86f15du, 0x0f6df08bu, 0x0f18edd0u, 0x0e91e943u, 0x0de3e3b3u, 0x0d20df39u, 0x0c4fda5bu, 0x0b73d53eu,
0x0a92cfebu, 0x09aeca6au, 0x08cbc515u, 0x07edbfb1u, 0x0715ba72u, 0x0647b53du, 0x0583b038u, 0x04ccab4fu,
0x0421a698u, 0x0384a205u, 0x02f69d9du, 0x02759968u, 0x02039560u, 0x019f9186u, 0x01488ddbu, 0x00fd8a60u,
0x00bf8715u, 0x008b83f9u, 0x0061810bu, 0x00417e4bu, 0x00287bbau, 0x00167956u, 0x000a771eu, 0x00037513u,
0x0e77f26au, 0x0e5df184u, 0x0e08ee8bu, 0x0d80e994u, 0x0cd4e3efu, 0x0c15df07u, 0x0b4ad9cdu, 0x0a77d441u,
0x099fce80u, 0x08c7c8aeu, 0x07f2c2d4u, 0x0722bd0cu, 0x065bb75bu, 0x059cb1ceu, 0x04e9ac58u, 0x0442a70eu,
0x03a7a1e9u, 0x031a9cf4u, 0x029b982du, 0x02289393u, 0x01c38f28u, 0x016b8aecu, 0x011e86e0u, 0x00dd8303u,
0x00a77f55u, 0x007a7bd5u, 0x00567882u, 0x0039755du, 0x00247263u, 0x00146f95u, 0x00096cf1u, 0x00036a77u,
0x0d8cf353u, 0x0d71f25au, 0x0d1bef1fu, 0x0c92e9bau, 0x0be7e3ffu, 0x0b2bdeadu, 0x0a66d91cu, 0x099ad31fu,
0x08cbcce1u, 0x07fdc6b2u, 0x0734c066u, 0x0671ba42u, 0x05b7b419u, 0x0507ae24u, 0x0462a847u, 0x03c9a29cu,
0x033d9d18u, 0x02be97c1u, 0x024c929au, 0x01e68da4u, 0x018c88dfu, 0x013e844du, 0x00fa7fe9u, 0x00c17bb7u,
0x009277b2u, 0x006b73dfu, 0x004b7037u, 0x00326cbdu, 0x0020696du, 0x00126648u, 0x0008634du, 0x00036079u,
0x0cbef41fu, 0x0ca3f311u, 0x0c4bef91u, 0x0bc0e9bau, 0x0b16e3e8u, 0x0a5dde36u, 0x099cd83eu, 0x08d7d1d1u,
0x0810cb1cu, 0x074cc488u, 0x068dbdd4u, 0x05d6b73cu, 0x0527b0b8u, 0x0484aa53u, 0x03eca418u, 0x03609e06u,
0x02e19822u, 0x026e9275u, 0x02078cf7u, 0x01ac87acu, 0x015c8296u, 0x01167db4u, 0x00db7904u, 0x00a97487u,
0x007f703bu, 0x005d6c20u, 0x00426833u, 0x002c6475u, 0x001c60e3u, 0x00105d7cu, 0x00085a3eu, 0x00025728u,
0x0c0af4d0u, 0x0beff3adu, 0x0b95efe5u, 0x0b08e998u, 0x0a5de3aeu, 0x09a8dda2u, 0x08ebd735u, 0x082ad05cu,
0x076ac948u, 0x06aec230u, 0x05f9bb1au, 0x054cb40du, 0x04a9ad2eu, 0x0411a65fu, 0x03859fc8u, 0x0304995bu,
0x02909321u, 0x02288d19u, 0x01cb874bu, 0x017981b3u, 0x01327c54u, 0x00f4772au, 0x00c07239u, 0x00946d7eu,
0x006f68f6u, 0x005264a4u, 0x003a6082u, 0x00275c90u, 0x001958cdu, 0x000e5538u, 0x000751cdu, 0x00024e8bu
);
vec2 environment_brdf_entry(ivec2 p) {
    uint encoded = environment_brdf_table[p.y * 32 + p.x];
    return vec2(float(encoded & 65535u), float(encoded >> 16u)) / 65535.0;
}
vec3 environment_brdf(float nv, float roughness, vec3 f0) {
    vec2 p = vec2(sqrt(clamp(nv, 0.0, 1.0)), clamp(roughness, 0.0, 1.0)) * 31.0;
    ivec2 lo = ivec2(floor(p));
    ivec2 hi = min(lo + ivec2(1), ivec2(31));
    vec2 f = fract(p);
    vec2 ab = mix(mix(environment_brdf_entry(lo), environment_brdf_entry(ivec2(hi.x, lo.y)), f.x),
                  mix(environment_brdf_entry(ivec2(lo.x, hi.y)), environment_brdf_entry(hi), f.x), f.y);
    return f0 * ab.x + vec3(ab.y);
}
// Environment BRDF lookup end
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
    vec3 ibl_specular = environment_brdf(nv, r, f0);
    float ao = has_occlusion != 0 ? mix(1.0, ((virtual_mask & 16) != 0 ? virtual_sample(uv, occlusion_map, virtual_occlusion_table, virtual_sizes[4], virtual_settings[4]) : texture(occlusion_map, uv)).r, occlusion_strength) : 1.0;
    vec3 emission = emissive * (has_emissive != 0 ? ((virtual_mask & 8) != 0 ? virtual_sample(uv, emissive_map, virtual_emissive_table, virtual_sizes[3], virtual_settings[3]) : texture(emissive_map, uv)).rgb : vec3(1));
    vec3 hemisphere = mix(ground_color, sky_color, clamp(n.y * 0.5 + 0.5, 0.0, 1.0));
    vec3 reflected = reflect(-v, n);
    vec3 environment = water_surface != 0 && environment_reflection > 0.0
        ? water_environment(reflected) : specular_environment(reflected, r, m);
    environment = mix(environment, (sky_color + ground_color) * 0.5, r * r);
    environment = local_reflection(environment, reflected, r);
    vec3 indirect = (ambient_color * hemisphere * base.rgb * (1.0 - m)
        + environment * ibl_specular * environment_reflection) * ao;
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
                * ibl_specular * ao * reflection_weight;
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
