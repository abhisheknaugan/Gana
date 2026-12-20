use super::*;
use crate::rig::{import_rig, ImportedRig};
use gana_core::SkinWeights;

#[cfg(test)]
#[path = "character_tests.rs"]
mod tests;

#[derive(Clone, Debug)]
pub struct ImportedCharacter {
    pub rig: ImportedRig,
    pub mesh: MeshAsset,
    /// One influence record per vertex, using skeleton indices.
    pub weights: Vec<SkinWeights>,
}

fn unsigned(access: &Access<'_>, row: usize, axis: usize, size: usize) -> Result<u32, String> {
    let offset = row * access.stride + axis * size;
    match size {
        1 => access
            .data
            .get(offset)
            .copied()
            .map(u32::from)
            .ok_or_else(|| "Truncated accessor".into()),
        2 => {
            let bytes = access
                .data
                .get(offset..offset + 2)
                .ok_or("Truncated accessor")?;
            Ok(u32::from(u16::from_le_bytes([bytes[0], bytes[1]])))
        }
        4 => u32_at(access.data, offset),
        _ => Err("Invalid component size".into()),
    }
}

/// Import one skinned mesh node and its rig. Vertices remain in mesh bind space.
pub fn import_gltf_character(path: &Path, node_index: usize) -> Result<ImportedCharacter, String> {
    let bytes = read_file(path, MAX_FILE)?;
    let (doc, bin) = source_document(&bytes, path)?;
    if !optional_array(&doc["extensionsRequired"], "extensionsRequired")?.is_empty() {
        return Err("Required glTF extensions are not supported".into());
    }
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers(&doc, bin, files)?;
    character(&doc, &buffers, node_index, source_name(path), files)
}

fn character(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    node_index: usize,
    name: String,
    files: SourceFiles<'_>,
) -> Result<ImportedCharacter, String> {
    let node = &doc["nodes"][node_index];
    let skin = number(&node["skin"], "skin index")?;
    let mesh_index = number(&node["mesh"], "mesh index")?;
    if !node["weights"].is_null() {
        return Err("Morph targets are not supported".into());
    }
    let rig = import_rig(doc, buffers, skin)?;
    let mesh = &doc["meshes"][mesh_index];
    if !mesh["weights"].is_null() {
        return Err("Morph targets are not supported".into());
    }
    let mut weights = Vec::new();
    for p in array(&mesh["primitives"], "mesh primitives")? {
        let attrs = &p["attributes"];
        if !attrs["JOINTS_1"].is_null() || !attrs["WEIGHTS_1"].is_null() {
            return Err("More than four skin influences are not supported".into());
        }
        let (positions, _) = accessor(
            doc,
            buffers,
            number(&attrs["POSITION"], "position")?,
            "VEC3",
            3,
            &[5126],
        )?;
        let ji = number(&attrs["JOINTS_0"], "joint accessor")?;
        let wi = number(&attrs["WEIGHTS_0"], "weight accessor")?;
        let (joints, js) = accessor(doc, buffers, ji, "VEC4", 4, &[5121, 5123])?;
        let (values, ws) = accessor(doc, buffers, wi, "VEC4", 4, &[5121, 5123, 5126])?;
        if joints.count != positions.count
            || values.count != positions.count
            || doc["accessors"][ji]["normalized"].as_bool() == Some(true)
            || (ws != 4 && doc["accessors"][wi]["normalized"].as_bool() != Some(true))
            || weights.len() + positions.count > MAX_VERTICES
        {
            return Err("Invalid skin attribute layout".into());
        }
        for row in 0..positions.count {
            let mut joint = [0_u16; 4];
            let mut weight = [0.; 4];
            for axis in 0..4 {
                let raw = unsigned(&values, row, axis, ws)?;
                weight[axis] = match ws {
                    1 => raw as f32 / 255.,
                    2 => raw as f32 / 65535.,
                    _ => f32::from_bits(raw),
                };
                let slot = unsigned(&joints, row, axis, js)? as usize;
                joint[axis] = if weight[axis] == 0. {
                    0
                } else {
                    *rig.skin_joints
                        .get(slot)
                        .ok_or("Skin joint slot out of range")? as u16
                };
            }
            weights.push(SkinWeights::new(
                joint,
                weight,
                rig.skeleton.joints().len(),
            )?);
        }
    }
    let mut geometry = Geometry::default();
    append_mesh(
        doc,
        buffers,
        mesh_index,
        Affine::default(),
        &mut geometry,
        files,
    )?;
    if geometry.vertices.len() != weights.len() {
        return Err("Skin vertex count mismatch".into());
    }
    Ok(ImportedCharacter {
        rig,
        mesh: finish_geometry(geometry, name)?,
        weights,
    })
}
