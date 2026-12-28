#version 330 core
layout(location=0) in vec3 vertex_position;
layout(location=1) in vec3 vertex_normal;
layout(location=2) in vec2 vertex_uv;
layout(location=3) in mat4 model;
layout(location=7) in mat3 normal_model;
uniform mat4 view_projection;
out vec3 world_position;
out vec3 world_normal;
out vec2 uv;
out vec2 local_xz;
flat out mat3 local_normal_model;
void main() {
    vec4 world = model * vec4(vertex_position, 1.0);
    world_position = world.xyz;
    world_normal = normal_model * vertex_normal;
    uv = vertex_uv;
    local_xz = vertex_position.xz;
    local_normal_model = normal_model;
    gl_Position = view_projection * world;
}
