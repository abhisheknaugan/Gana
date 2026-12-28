//! Shared instanced material shader sources. Output is linear RGB.

pub const INSTANCED_MATERIAL_VERTEX: &str = include_str!("../shaders/instanced_material.vert");
pub const INSTANCED_MATERIAL_FRAGMENT: &str = include_str!("../shaders/instanced_material.frag");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_and_material_use_identical_virtual_sampling() {
        let depth = include_str!("../shaders/directional_depth.frag");
        let sampling = |source: &'static str| {
            source
                .split_once("// Resolve each bilinear tap independently so filtering crosses page boundaries.")
                .unwrap()
                .1
                .split_once("void main()")
                .map(|(body, _)| body)
        };
        // The material shader has lighting functions between sampling and main.
        let body = |source: &'static str| {
            sampling(source)
                .unwrap()
                .split_once("vec3 safe_normal")
                .map_or_else(|| sampling(source).unwrap(), |(sampling, _)| sampling)
                .trim()
        };
        assert_eq!(
            body(INSTANCED_MATERIAL_FRAGMENT)
                .lines()
                .collect::<Vec<_>>(),
            body(depth).lines().collect::<Vec<_>>()
        );
    }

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
