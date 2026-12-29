//! Shared instanced material shader sources. Output is linear RGB.

pub const INSTANCED_MATERIAL_VERTEX: &str = include_str!("../shaders/instanced_material.vert");
pub const INSTANCED_MATERIAL_FRAGMENT: &str = include_str!("../shaders/instanced_material.frag");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_reflection_uses_the_same_cloud_field_as_the_sky() {
        let sky = crate::SKY_FRAGMENT
            .split_once("float hash(vec2 p)")
            .unwrap()
            .1
            .split_once("vec3 encode(vec3 c)")
            .unwrap()
            .0;
        let water = INSTANCED_MATERIAL_FRAGMENT
            .split_once("float hash(vec2 p)")
            .unwrap()
            .1
            .split_once("vec3 water_environment(vec3 d)")
            .unwrap()
            .0;
        assert_eq!(
            sky.lines().collect::<Vec<_>>(),
            water.lines().collect::<Vec<_>>()
        );
    }

    #[test]
    fn virtual_material_channels_have_independent_sampling_bindings() {
        for (index, map, table) in [
            (0, "base_map", "virtual_table"),
            (1, "normal_map", "virtual_normal_table"),
            (2, "metallic_roughness_map", "virtual_mr_table"),
            (3, "emissive_map", "virtual_emissive_table"),
            (4, "occlusion_map", "virtual_occlusion_table"),
        ] {
            let call = format!(
                "virtual_sample(uv, {map}, {table}, virtual_sizes[{index}], virtual_settings[{index}])"
            );
            assert!(INSTANCED_MATERIAL_FRAGMENT.contains(&call));
            assert!(INSTANCED_MATERIAL_FRAGMENT.contains(&format!("virtual_mask & {}", 1 << index)));
        }
    }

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
        assert_eq!(
            body(depth).lines().collect::<Vec<_>>(),
            include_str!("../shaders/virtual_sampling.glsl")
                .split_once("// Resolve each bilinear tap independently so filtering crosses page boundaries.")
                .unwrap()
                .1
                .trim()
                .lines()
                .collect::<Vec<_>>()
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
