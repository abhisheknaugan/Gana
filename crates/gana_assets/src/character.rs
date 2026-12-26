use super::*;
use crate::rig::{import_rig, ImportedRig};
use gana_core::{Interpolation, MorphAnimation, MorphDelta, MorphKey, MorphTarget, SkinWeights};

#[cfg(test)]
#[path = "character_tests.rs"]
mod tests;

#[derive(Clone, Debug)]
pub struct ImportedCharacter {
    pub rig: ImportedRig,
    pub mesh: MeshAsset,
    /// One influence record per vertex, using skeleton indices.
    pub weights: Vec<SkinWeights>,
    pub morph_targets: Vec<MorphTarget>,
    pub morph_weights: Vec<f32>,
    pub morph_animations: Vec<MorphAnimation>,
    pub morph_animation_indices: Vec<usize>,
}

/// Read-only summary of one successfully imported skinned node.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterImportSummary {
    pub vertices: usize,
    pub triangles: usize,
    pub joints: usize,
    pub animation_clips: usize,
    pub morph_targets: usize,
    pub morph_animations: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct CharacterImportAudit {
    pub node: usize,
    pub name: Option<String>,
    pub result: Result<CharacterImportSummary, String>,
}

/// Static geometry checked in the default scene of a mixed glTF source.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticNodeAudit {
    pub node: usize,
    pub result: Result<MeshAuditSummary, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshAuditSummary {
    pub vertices: usize,
    pub triangles: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

fn mesh_audit_summary(mesh: &MeshAsset) -> MeshAuditSummary {
    let vertices = mesh.mesh.vertices();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for vertex in vertices {
        for axis in 0..3 {
            min[axis] = min[axis].min(vertex[axis]);
            max[axis] = max[axis].max(vertex[axis]);
        }
    }
    MeshAuditSummary {
        vertices: vertices.len(),
        triangles: mesh.mesh.triangles().len(),
        bounds_min: min,
        bounds_max: max,
    }
}

/// Validate static mesh nodes alongside skinned nodes without writing products.
pub fn audit_gltf_static_nodes(path: &Path) -> Result<Vec<StaticNodeAudit>, String> {
    let bytes = read_file(path, MAX_FILE)?;
    let (doc, bin) = source_document(&bytes, path)?;
    if !optional_array(&doc["extensionsRequired"], "extensionsRequired")?.is_empty() {
        return Err("Required glTF extensions are not supported".into());
    }
    let nodes = optional_array(&doc["nodes"], "nodes")?;
    if nodes.len() > 100_000 {
        return Err("Too many glTF nodes".into());
    }
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let scenes = optional_array(&doc["scenes"], "scenes")?;
    let roots = if scenes.is_empty() {
        let mut children = HashSet::new();
        for node in &nodes {
            for child in optional_array(&node["children"], "children")? {
                children.insert(number(child, "child index")?);
            }
        }
        (0..nodes.len())
            .filter(|i| !children.contains(i))
            .collect::<Vec<_>>()
    } else {
        let index = opt_num(&doc["scene"], "default scene", 0)?;
        let scene = scenes.get(index).ok_or("Missing default scene")?;
        optional_array(&scene["nodes"], "scene nodes")?
            .into_iter()
            .map(|v| number(v, "root node"))
            .collect::<Result<Vec<_>, _>>()?
    };
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers(&doc, bin, files)?;
    let mut stack: Vec<_> = roots
        .into_iter()
        .rev()
        .map(|i| (i, Affine::default()))
        .collect();
    let mut visited = HashSet::new();
    let mut results = Vec::new();
    let mut vertex_count = 0usize;
    while let Some((index, parent)) = stack.pop() {
        if !visited.insert(index) {
            return Err("Repeated or cyclic glTF node".into());
        }
        let node = *nodes.get(index).ok_or("Node index out of range")?;
        let world = parent.compose(node_transform(node)?);
        if node["skin"].is_null() && !node["mesh"].is_null() {
            let result = (|| {
                if !node["weights"].is_null() {
                    return Err("Static morph weights are not supported".into());
                }
                let mut geometry = Geometry::default();
                append_mesh(
                    &doc,
                    &buffers,
                    number(&node["mesh"], "mesh index")?,
                    world,
                    &mut geometry,
                    files,
                    false,
                )?;
                let mesh = finish_geometry(geometry, source_name(path))?;
                Ok(mesh_audit_summary(&mesh))
            })();
            if let Ok(summary) = &result {
                vertex_count = vertex_count.saturating_add(summary.vertices);
                if vertex_count > MAX_VERTICES {
                    return Err("Static scene exceeds vertex audit limit".into());
                }
            }
            results.push(StaticNodeAudit {
                node: index,
                result,
            });
        }
        for child in optional_array(&node["children"], "children")?
            .into_iter()
            .rev()
        {
            stack.push((number(child, "child index")?, world));
        }
    }
    if visited.is_empty() {
        return Err("No root nodes in glTF scene".into());
    }
    Ok(results)
}

/// Validate every skinned mesh node using the character importer. No cache is written.
/// Document and buffers are loaded once. Individual node failures are retained.
pub fn audit_gltf_characters(path: &Path) -> Result<Vec<CharacterImportAudit>, String> {
    let bytes = read_file(path, MAX_FILE)?;
    let (doc, bin) = source_document(&bytes, path)?;
    if !optional_array(&doc["extensionsRequired"], "extensionsRequired")?.is_empty() {
        return Err("Required glTF extensions are not supported".into());
    }
    let nodes = optional_array(&doc["nodes"], "nodes")?;
    let indices: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| !node["mesh"].is_null() && !node["skin"].is_null())
        .map(|(index, _)| index)
        .collect();
    if indices.len() > 128 {
        return Err("Too many skinned mesh nodes for character audit".into());
    }
    if indices.is_empty() {
        return Ok(Vec::new());
    }
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers(&doc, bin, files)?;
    Ok(indices
        .into_iter()
        .map(|node| {
            let result = character(&doc, &buffers, node, source_name(path), files).map(|c| {
                let mesh = mesh_audit_summary(&c.mesh);
                CharacterImportSummary {
                    vertices: c.mesh.mesh.vertices().len(),
                    triangles: c.mesh.mesh.triangles().len(),
                    joints: c.rig.skeleton.joints().len(),
                    animation_clips: c.rig.clips.len(),
                    morph_targets: c.morph_targets.len(),
                    morph_animations: c.morph_animations.len(),
                    bounds_min: mesh.bounds_min,
                    bounds_max: mesh.bounds_max,
                }
            });
            CharacterImportAudit {
                node,
                name: nodes[node]["name"].as_str().map(str::to_owned),
                result,
            }
        })
        .collect())
}

fn morph_animations(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    node: usize,
    count: usize,
) -> Result<Vec<(usize, MorphAnimation)>, String> {
    let mut result = Vec::new();
    for (index, anim) in optional_array(&doc["animations"], "animations")?
        .into_iter()
        .enumerate()
    {
        let mut found = false;
        for channel in array(&anim["channels"], "animation channels")? {
            let target = &channel["target"];
            if target["path"].as_str() != Some("weights")
                || target["node"].is_null()
                || number(&target["node"], "animation node")? != node
            {
                continue;
            }
            if found || count == 0 {
                return Err("Invalid morph animation channel".into());
            }
            found = true;
            let samplers = array(&anim["samplers"], "animation samplers")?;
            let sampler = *samplers
                .get(number(&channel["sampler"], "sampler")?)
                .ok_or("Missing morph sampler")?;
            let mode = match sampler["interpolation"].as_str().unwrap_or("LINEAR") {
                "STEP" => Interpolation::Step,
                "LINEAR" => Interpolation::Linear,
                "CUBICSPLINE" => Interpolation::Cubic,
                _ => return Err("Unsupported morph interpolation".into()),
            };
            let (times, _) = accessor(
                doc,
                buffers,
                number(&sampler["input"], "input")?,
                "SCALAR",
                1,
                &[5126],
            )?;
            let (values, _) = accessor(
                doc,
                buffers,
                number(&sampler["output"], "output")?,
                "SCALAR",
                1,
                &[5126],
            )?;
            let factor = if mode == Interpolation::Cubic { 3 } else { 1 };
            if times.count.saturating_mul(count) > 4_000_000
                || values.count != times.count * count * factor
            {
                return Err("Morph animation output count mismatch".into());
            }
            let read = |i: usize| -> Result<f32, String> {
                Ok(f32::from_bits(u32_at(&values.data, i * values.stride)?))
            };
            let mut keys = Vec::with_capacity(times.count);
            for i in 0..times.count {
                let time = f32::from_bits(u32_at(&times.data, i * times.stride)?);
                let start = i * count * factor;
                let values = (0..count)
                    .map(|j| read(start + usize::from(factor == 3) * count + j))
                    .collect::<Result<Vec<_>, _>>()?;
                let incoming = if factor == 3 {
                    (0..count)
                        .map(|j| read(start + j))
                        .collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![0.; count]
                };
                let outgoing = if factor == 3 {
                    (0..count)
                        .map(|j| read(start + 2 * count + j))
                        .collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![0.; count]
                };
                keys.push(MorphKey {
                    time,
                    values,
                    incoming,
                    outgoing,
                });
            }
            result.push((
                index,
                MorphAnimation::new(
                    anim["name"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("Animation {index}")),
                    mode,
                    keys,
                    count,
                )?,
            ));
        }
    }
    Ok(result)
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
        4 => u32_at(&access.data, offset),
        _ => Err("Invalid component size".into()),
    }
}

/// Import one skinned mesh node and its rig. Vertices remain in mesh bind space.
pub fn import_gltf_character(path: &Path, node_index: usize) -> Result<ImportedCharacter, String> {
    import_character_node(path, Some(node_index))
}

/// Import the first node containing both a mesh and a skin.
pub fn import_first_gltf_character(path: &Path) -> Result<ImportedCharacter, String> {
    import_character_node(path, None)
}

fn import_character_node(
    path: &Path,
    requested: Option<usize>,
) -> Result<ImportedCharacter, String> {
    let bytes = read_file(path, MAX_FILE)?;
    let (doc, bin) = source_document(&bytes, path)?;
    if !optional_array(&doc["extensionsRequired"], "extensionsRequired")?.is_empty() {
        return Err("Required glTF extensions are not supported".into());
    }
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers(&doc, bin, files)?;
    let node_index = match requested {
        Some(index) => index,
        None => array(&doc["nodes"], "nodes")?
            .iter()
            .position(|n| !n["mesh"].is_null() && !n["skin"].is_null())
            .ok_or("No skinned mesh node found")?,
    };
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
    if skin >= array(&doc["skins"], "skins")?.len() {
        return Err("Skin index out of range".into());
    }
    if mesh_index >= array(&doc["meshes"], "meshes")?.len() {
        return Err("Mesh index out of range".into());
    }
    let rig = import_rig(doc, buffers, skin)?;
    let mesh = &doc["meshes"][mesh_index];
    let mut weights = Vec::new();
    let mut shapes: Vec<Vec<MorphDelta>> = Vec::new();
    let mut shape_count = None;
    let mut delta_count = 0usize;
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
        let targets = optional_array(&p["targets"], "morph targets")?;
        if targets.len() > 128 || shape_count.is_some_and(|n| n != targets.len()) {
            return Err("Inconsistent or excessive morph targets".into());
        }
        shape_count = Some(targets.len());
        if shapes.is_empty() {
            shapes.resize_with(targets.len(), Vec::new);
        }
        let base = weights.len();
        for (shape, target) in targets.iter().enumerate() {
            if !target["TANGENT"].is_null() {
                return Err("Morph tangent deltas are not supported".into());
            }
            let mut channels = [None, None];
            for (i, name) in ["POSITION", "NORMAL"].into_iter().enumerate() {
                if !target[name].is_null() {
                    let (access, _) = accessor(
                        doc,
                        buffers,
                        number(&target[name], name)?,
                        "VEC3",
                        3,
                        &[5126],
                    )?;
                    if access.count != positions.count {
                        return Err("Morph vertex count mismatch".into());
                    }
                    channels[i] = Some(access);
                }
            }
            for row in 0..positions.count {
                let mut delta = [[0.; 3]; 2];
                for (i, channel) in channels.iter().enumerate() {
                    if let Some(access) = channel {
                        for (axis, value) in delta[i].iter_mut().enumerate() {
                            *value = f32::from_bits(u32_at(
                                &access.data,
                                row * access.stride + axis * 4,
                            )?);
                        }
                    }
                }
                if delta.iter().flatten().any(|v| !v.is_finite()) {
                    return Err("Non-finite morph delta".into());
                }
                if delta != [[0.; 3]; 2] {
                    delta_count += 1;
                    if delta_count > 4_000_000 {
                        return Err("Morph deltas exceed import limit".into());
                    }
                    shapes[shape].push(MorphDelta {
                        vertex: base + row,
                        position: delta[0],
                        normal: delta[1],
                    });
                }
            }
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
        true,
    )?;
    if geometry.vertices.len() != weights.len() {
        return Err("Skin vertex count mismatch".into());
    }
    let names = optional_array(&mesh["extras"]["targetNames"], "morph target names")?;
    let morph_targets = shapes
        .into_iter()
        .enumerate()
        .map(|(i, deltas)| {
            let name = names
                .get(i)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Shape {i}"));
            MorphTarget::new(name, weights.len(), deltas)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let defaults = if !node["weights"].is_null() {
        &node["weights"]
    } else {
        &mesh["weights"]
    };
    let morph_weights = if defaults.is_null() {
        vec![0.; morph_targets.len()]
    } else {
        let values = array(defaults, "morph weights")?;
        if values.len() != morph_targets.len() {
            return Err("Morph weight count mismatch".into());
        }
        values
            .into_iter()
            .map(|v| {
                v.as_f32()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| "Invalid morph weight".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let (morph_animation_indices, morph_animations) =
        morph_animations(doc, buffers, node_index, morph_targets.len())?
            .into_iter()
            .unzip();
    Ok(ImportedCharacter {
        rig,
        mesh: finish_geometry(geometry, name)?,
        weights,
        morph_targets,
        morph_weights,
        morph_animations,
        morph_animation_indices,
    })
}
