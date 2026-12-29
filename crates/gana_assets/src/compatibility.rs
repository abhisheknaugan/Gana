use super::{number, opt_num, optional_array, read_model_document};
use json::JsonValue;
use std::{collections::BTreeSet, path::Path};

/// A source feature that the static importer cannot fully represent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportNotice {
    pub location: String,
    pub message: String,
}

/// Inspect static glTF compatibility without loading buffers or modifying a cache.
pub fn inspect_gltf_compatibility(path: &Path) -> Result<Vec<ImportNotice>, String> {
    let (doc, _) = read_model_document(path, false)?;
    inspect(&doc)
}

fn inspect(doc: &JsonValue) -> Result<Vec<ImportNotice>, String> {
    if doc["asset"]["version"].as_str() != Some("2.0") {
        return Err("Only glTF 2.0 is supported".into());
    }
    let mut notices = Vec::new();
    let mut add = |location: String, message: String| {
        if notices.len() < 200 {
            notices.push(ImportNotice { location, message });
        }
    };
    let required = optional_array(&doc["extensionsRequired"], "extensionsRequired")?;
    let required_names: BTreeSet<_> = required.iter().filter_map(|v| v.as_str()).collect();
    for name in &required_names {
        if *name == "KHR_texture_transform" {
            continue;
        }
        add(
            "Document".into(),
            format!("Required extension {name} prevents import"),
        );
    }
    for extension in optional_array(&doc["extensionsUsed"], "extensionsUsed")? {
        if let Some(name) = extension.as_str() {
            if !required_names.contains(name) && name != "KHR_texture_transform" {
                add(
                    "Document".into(),
                    format!("Extension {name} may be ignored or rejected"),
                );
            }
        }
    }
    if !optional_array(&doc["animations"], "animations")?.is_empty() {
        add(
            "Document".into(),
            "Static import omits animation tracks".into(),
        );
    }
    for (i, node) in optional_array(&doc["nodes"], "nodes")?.iter().enumerate() {
        if !node["skin"].is_null() || !node["weights"].is_null() {
            add(
                format!("Node {i}"),
                "Skinned or weighted nodes require character import".into(),
            );
        }
    }
    for (i, mesh) in optional_array(&doc["meshes"], "meshes")?.iter().enumerate() {
        for (j, primitive) in optional_array(&mesh["primitives"], "primitives")?
            .iter()
            .enumerate()
        {
            let location = format!("Mesh {i}, primitive {j}");
            if !matches!(opt_num(&primitive["mode"], "primitive mode", 4)?, 4..=6) {
                add(
                    location.clone(),
                    "Only triangles, triangle strips and triangle fans are supported".into(),
                );
            }
            if !primitive["targets"].is_null() {
                add(
                    location.clone(),
                    "Morph targets require character import".into(),
                );
            }
            if !primitive["attributes"]["COLOR_0"].is_null() {
                add(
                    location.clone(),
                    "Vertex colors are omitted by static import".into(),
                );
            }
            if !primitive["material"].is_null() {
                let index = number(&primitive["material"], "material index")?;
                let material = &doc["materials"][index];
                match super::material_texture_coordinates(material) {
                    Ok(Some(uv)) => {
                        let attribute = format!("TEXCOORD_{}", uv.set);
                        if primitive["attributes"][attribute.as_str()].is_null() {
                            add(location, format!("Textured primitives require {attribute}"));
                        }
                    }
                    Err(error) => add(location, error),
                    Ok(None) => {}
                }
            }
        }
    }
    for (i, material) in optional_array(&doc["materials"], "materials")?
        .iter()
        .enumerate()
    {
        let location = format!("Material {i}");
        if let Err(error) = super::material_texture_coordinates(material) {
            add(location.clone(), error);
        }
        match material["alphaMode"].as_str().unwrap_or("OPAQUE") {
            "OPAQUE" => {}
            "MASK" => add(
                location.clone(),
                "Alpha masking is imported as opaque".into(),
            ),
            "BLEND" if !material["pbrMetallicRoughness"]["baseColorTexture"].is_null() => {
                add(
                    location.clone(),
                    "Texture alpha blending is not supported by the preview".into(),
                );
            }
            "BLEND" => {}
            _ => add(location.clone(), "Invalid glTF alpha mode".into()),
        }
        if material["doubleSided"].as_bool() == Some(true) {
            add(location, "Double-sided lighting is not supported".into());
        }
    }
    Ok(notices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_vertex_colors_and_missing_texture_coordinates() {
        let doc = json::parse(
            r#"{
            "asset":{"version":"2.0"},
            "meshes":[{"primitives":[{"material":0,"attributes":{"COLOR_0":1}}]}],
            "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0,"texCoord":1}}}]
        }"#,
        )
        .unwrap();
        let notices = inspect(&doc).unwrap();
        assert_eq!(notices.len(), 2);
        assert!(notices.iter().any(|n| n.message.contains("Vertex colors")));
        assert!(notices.iter().any(|n| n.message.contains("TEXCOORD_1")));
    }

    #[test]
    fn accepts_required_texture_transform_and_reports_conflicting_maps() {
        let doc = json::parse(
            r#"{
            "asset":{"version":"2.0"},"extensionsRequired":["KHR_texture_transform"],
            "meshes":[{"primitives":[{"material":0,"attributes":{"TEXCOORD_1":1}}]}],
            "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0,
            "extensions":{"KHR_texture_transform":{"texCoord":1,"scale":[2,2]}}}}}]
        }"#,
        )
        .unwrap();
        assert!(inspect(&doc).unwrap().is_empty());
        let mut conflicting = doc;
        conflicting["materials"][0]["normalTexture"] = json::parse(r#"{"index":1}"#).unwrap();
        assert!(inspect(&conflicting)
            .unwrap()
            .iter()
            .any(|notice| notice.message.contains("different UV")));
    }

    #[test]
    fn alpha_notices_distinguish_factor_blending_from_texture_and_mask() {
        let doc = json::parse(r#"{"asset":{"version":"2.0"},"materials":[{"alphaMode":"BLEND"},{"alphaMode":"BLEND","pbrMetallicRoughness":{"baseColorTexture":{"index":0}}},{"alphaMode":"MASK"},{}]}"#).unwrap();
        let notices = inspect(&doc).unwrap();
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[0].location, "Material 1");
        assert_eq!(notices[1].location, "Material 2");
    }

    #[test]
    fn reports_material_losses_and_required_extensions() {
        let doc = json::parse(r#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_test"],"extensionsUsed":["KHR_test","KHR_other"],"materials":[{"emissiveFactor":[0,1,0],"emissiveTexture":{"index":0,"texCoord":1},"occlusionTexture":{"index":0},"alphaMode":"MASK","doubleSided":true},{}]}"#).unwrap();
        let notices = inspect(&doc).unwrap();
        assert_eq!(notices.len(), 5);
        assert_eq!(
            notices
                .iter()
                .filter(|n| n.location == "Material 0")
                .count(),
            3
        );
        assert!(notices[0].message.contains("prevents import"));
    }

    #[test]
    fn rejects_wrong_version_and_bounds_notices() {
        assert!(inspect(&json::parse(r#"{"asset":{"version":"1.0"}}"#).unwrap()).is_err());
        let materials = vec![r#"{"doubleSided":true}"#; 250].join(",");
        let doc = json::parse(&format!(
            r#"{{"asset":{{"version":"2.0"}},"materials":[{materials}]}}"#
        ))
        .unwrap();
        assert_eq!(inspect(&doc).unwrap().len(), 200);
    }

    #[test]
    fn accepts_triangle_strip_and_fan_modes() {
        let doc = json::parse(r#"{"asset":{"version":"2.0"},"meshes":[{"primitives":[{"mode":4},{"mode":5},{"mode":6},{"mode":0}]}]}"#).unwrap();
        let notices = inspect(&doc).unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].location, "Mesh 0, primitive 3");
    }

    #[test]
    fn reports_static_geometry_limitations() {
        let doc = json::parse(r#"{"asset":{"version":"2.0"},"animations":[{}],"nodes":[{"skin":0}],"meshes":[{"primitives":[{"mode":1,"targets":[{}]}]}]}"#).unwrap();
        let notices = inspect(&doc).unwrap();
        assert_eq!(notices.len(), 4);
        assert!(notices.iter().any(|n| n.message.contains("animation")));
        assert!(notices.iter().any(|n| n.message.contains("triangle")));
    }
}
