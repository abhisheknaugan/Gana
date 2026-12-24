#version 330 core
in vec2 uv;
out vec4 color;
uniform sampler2D hdr_image;
uniform float exposure;
uniform int encode_srgb;
vec3 linear_to_srgb(vec3 c) {
    return mix(12.92 * c, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
void main() {
    vec4 hdr = texture(hdr_image, uv);
    vec3 rgb = max(hdr.rgb, vec3(0)) * exp2(exposure);
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    if (peak > 0.8) {
        float mapped = 0.8 + 0.2 * (1.0 - exp(-(peak - 0.8) / 0.2));
        rgb *= mapped / peak;
    }
    rgb = clamp(rgb, 0.0, 1.0);
    color = vec4(encode_srgb != 0 ? linear_to_srgb(rgb) : rgb, hdr.a);
}
