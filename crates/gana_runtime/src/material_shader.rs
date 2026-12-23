//! Shared instanced material shader sources. Output is linear RGB.

pub const INSTANCED_MATERIAL_VERTEX: &str = include_str!("../shaders/instanced_material.vert");
pub const INSTANCED_MATERIAL_FRAGMENT: &str = include_str!("../shaders/instanced_material.frag");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_sources_declare_instance_layout_and_material_inputs() {
        for attribute in [
            "vertex_position",
            "vertex_normal",
            "vertex_uv",
            "mat4 model",
            "mat3 normal_model",
        ] {
            assert!(INSTANCED_MATERIAL_VERTEX.contains(attribute));
        }
        for map in [
            "base_map",
            "normal_map",
            "metallic_roughness_map",
            "emissive_map",
            "occlusion_map",
        ] {
            assert!(INSTANCED_MATERIAL_FRAGMENT.contains(map));
        }
    }
}
