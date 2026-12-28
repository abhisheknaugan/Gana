#version 330 core
in vec2 uv;
uniform vec4 base_color;
uniform sampler2D base_map;
uniform int has_base;
uniform sampler2D virtual_atlas;
uniform sampler2D virtual_table;
uniform vec3 virtual_size;
uniform int virtual_root;
uniform int virtual_columns;
uniform int virtual_base;
// Resolve each bilinear tap independently so filtering crosses page boundaries.
vec4 virtual_texel(ivec2 p, int mip) {
    int scale = 1 << mip;
    ivec2 size = (ivec2(virtual_size.xy) + scale - 1) / scale;
    p = ((p % size) + size) % size;
    int tile = int(virtual_size.z);
    int row = 0;
    for (int i = 0; i < mip; ++i) {
        int span = tile << i;
        row += (int(virtual_size.y) + span - 1) / span;
    }
    ivec2 page = p / tile;
    vec4 entry = texelFetch(virtual_table, ivec2(page.x, row + page.y), 0);
    ivec4 bytes = ivec4(round(entry * 255.0));
    if (bytes.a == 0 || bytes.b < mip) return vec4(1.0, 0.0, 1.0, 1.0);
    int slot = bytes.r + bytes.g * 256;
    ivec2 local = (p >> (bytes.b - mip)) % tile;
    ivec2 origin = ivec2(slot % virtual_columns, slot / virtual_columns) * tile;
    return texelFetch(virtual_atlas, origin + local, 0);
}
vec4 virtual_bilinear(vec2 coord, int mip) {
    vec2 p = fract(coord) * virtual_size.xy / exp2(float(mip)) - 0.5;
    ivec2 lo = ivec2(floor(p));
    vec2 f = fract(p);
    return mix(mix(virtual_texel(lo, mip), virtual_texel(lo + ivec2(1, 0), mip), f.x),
        mix(virtual_texel(lo + ivec2(0, 1), mip), virtual_texel(lo + ivec2(1, 1), mip), f.x), f.y);
}
vec4 virtual_sample(vec2 coord) {
    vec2 dx = dFdx(coord) * virtual_size.xy, dy = dFdy(coord) * virtual_size.xy;
    float lod = clamp(log2(max(max(length(dx), length(dy)), 1.0)), 0.0, float(virtual_root));
    int lo = int(floor(lod)), hi = min(lo + 1, virtual_root);
    return mix(virtual_bilinear(coord, lo), virtual_bilinear(coord, hi), fract(lod));
}
void main() {
    // Blended surfaces do not cast opaque directional shadows.
    if (base_color.a < 1.0) discard;
    if (has_base != 0 && (virtual_base != 0 ? virtual_sample(uv).a : texture(base_map, uv).a) < 0.5) discard;
}
