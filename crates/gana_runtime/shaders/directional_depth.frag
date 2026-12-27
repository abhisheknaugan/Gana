#version 330 core
in vec2 uv;
uniform vec4 base_color;
uniform sampler2D base_map;
uniform int has_base;
void main() {
    // Blended surfaces do not cast opaque directional shadows.
    if (base_color.a < 1.0) discard;
    if (has_base != 0 && texture(base_map, uv).a < 0.5) discard;
}
