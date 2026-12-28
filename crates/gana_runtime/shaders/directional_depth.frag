#version 330 core
in vec2 uv;
uniform vec4 base_color;
uniform sampler2D base_map;
uniform int has_base;
uniform sampler2D virtual_table;
uniform vec3 virtual_sizes[5];
uniform vec3 virtual_settings[5];
uniform int virtual_mask;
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
    int root = int(settings.x);
    float lod = clamp(log2(max(max(length(dx), length(dy)), 1.0)), 0.0, float(root));
    int lo = int(floor(lod)), hi = min(lo + 1, root);
    return mix(virtual_bilinear(coord, lo, atlas, table, info, settings), virtual_bilinear(coord, hi, atlas, table, info, settings), fract(lod));
}
void main() {
    // Blended surfaces do not cast opaque directional shadows.
    if (base_color.a < 1.0) discard;
    if (has_base != 0 && ((virtual_mask & 1) != 0 ? virtual_sample(uv, base_map, virtual_table, virtual_sizes[0], virtual_settings[0]).a : texture(base_map, uv).a) < 0.5) discard;
}
