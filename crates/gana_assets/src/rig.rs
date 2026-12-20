use super::*;
use gana_core::{
    AnimationClip, AnimationTrack, Interpolation, Joint, JointPose, Keyframe, Skeleton,
    TrackProperty,
};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct ImportedRig {
    pub skeleton: Skeleton,
    pub clips: Vec<AnimationClip>,
    pub clip_indices: Vec<usize>,
    /// Maps glTF skin joint slots to indices in the skeleton.
    pub skin_joints: Vec<usize>,
}

fn float_vector(access: &Access<'_>, index: usize, components: usize) -> Result<[f32; 4], String> {
    let mut result = [0.; 4];
    for (axis, value) in result.iter_mut().enumerate().take(components) {
        *value = f32::from_bits(u32_at(access.data, index * access.stride + axis * 4)?);
        if !value.is_finite() {
            return Err("Non-finite animation accessor".into());
        }
    }
    Ok(result)
}

fn matrix(access: &Access<'_>, index: usize) -> Result<Affine, String> {
    let mut m = [0.; 16];
    for (i, v) in m.iter_mut().enumerate() {
        *v = f32::from_bits(u32_at(access.data, index * access.stride + i * 4)?);
    }
    if !m.iter().all(|v| v.is_finite())
        || m[3].abs() > 1e-5
        || m[7].abs() > 1e-5
        || m[11].abs() > 1e-5
        || (m[15] - 1.).abs() > 1e-5
    {
        return Err("Invalid inverse bind matrix".into());
    }
    Ok(Affine {
        basis: [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]],
        translation: [m[12], m[13], m[14]],
    })
}

/// Import a skin and the animation channels affecting its joints and ancestors.
/// Mesh geometry is imported separately. Compressed and sparse accessors are rejected.
pub fn import_gltf_rig(path: &Path, skin_index: usize) -> Result<ImportedRig, String> {
    let bytes = read_file(path, MAX_FILE)?;
    let (doc, bin) = source_document(&bytes, path)?;
    if !optional_array(&doc["extensionsRequired"], "extensionsRequired")?.is_empty() {
        return Err("Required glTF extensions are not supported".into());
    }
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers(&doc, bin, files)?;
    import_rig(&doc, &buffers, skin_index)
}

pub(super) fn import_rig(
    doc: &JsonValue,
    buffers: &[Vec<u8>],
    skin_index: usize,
) -> Result<ImportedRig, String> {
    let nodes = array(&doc["nodes"], "nodes")?;
    if nodes.len() > 100_000 {
        return Err("Too many glTF nodes".into());
    }
    let skin = &doc["skins"][skin_index];
    let slots = array(&skin["joints"], "skin joints")?
        .into_iter()
        .map(|v| number(v, "joint node"))
        .collect::<Result<Vec<_>, _>>()?;
    if slots.is_empty()
        || slots.len() > 4096
        || slots.iter().any(|&i| i >= nodes.len())
        || slots.iter().copied().collect::<HashSet<_>>().len() != slots.len()
    {
        return Err("Invalid skin joints".into());
    }
    let mut parents = vec![None; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for child in optional_array(&node["children"], "children")? {
            let c = number(child, "child node")?;
            if c >= nodes.len() || c == i || parents[c].replace(i).is_some() {
                return Err("Invalid or multiply parented node".into());
            }
        }
    }
    let mut included = HashSet::new();
    for &slot in &slots {
        let mut cursor = Some(slot);
        let mut chain = HashSet::new();
        while let Some(i) = cursor {
            if !chain.insert(i) {
                return Err("Cyclic skin hierarchy".into());
            }
            included.insert(i);
            if included.len() > 4096 {
                return Err("Skin hierarchy exceeds joint limit".into());
            }
            cursor = parents[i];
        }
    }
    let mut indices: Vec<_> = included.into_iter().collect();
    indices.sort_unstable();
    let map: HashMap<_, _> = indices.iter().enumerate().map(|(j, &n)| (n, j)).collect();
    let joints = indices
        .iter()
        .map(|&i| {
            let node = nodes[i];
            let name = node["name"].as_str().unwrap_or("joint");
            Ok(Joint {
                name: format!("{name} [{i}]"),
                parent: parents[i].map(|p| map[&p]),
                rest: JointPose::from_affine(node_transform(node)?)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let skeleton = Skeleton::new(joints)?;
    let skin_joints: Vec<_> = slots.iter().map(|n| map[n]).collect();
    let mut inverse = skeleton.inverse_bind().to_vec();
    if skin["inverseBindMatrices"].is_null() {
        for &joint in &skin_joints {
            inverse[joint] = Affine::default();
        }
    } else {
        let index = number(&skin["inverseBindMatrices"], "inverse bind accessor")?;
        let (access, _) = accessor(doc, buffers, index, "MAT4", 16, &[5126])?;
        if access.count != slots.len() {
            return Err("Inverse bind count mismatch".into());
        }
        for (i, &joint) in skin_joints.iter().enumerate() {
            inverse[joint] = matrix(&access, i)?;
        }
    }
    let skeleton = skeleton.with_inverse_bind(inverse)?;
    let mut clips = Vec::new();
    let mut clip_indices = Vec::new();
    for (index, anim) in optional_array(&doc["animations"], "animations")?
        .into_iter()
        .enumerate()
    {
        let samplers = array(&anim["samplers"], "animation samplers")?;
        let mut tracks = Vec::new();
        for channel in array(&anim["channels"], "animation channels")? {
            let target = &channel["target"];
            if target["node"].is_null() {
                return Err("Animation target node is missing".into());
            }
            let node = number(&target["node"], "animation node")?;
            if node >= nodes.len() {
                return Err("Animation node out of range".into());
            }
            let Some(&joint) = map.get(&node) else {
                continue;
            };
            if target["path"].as_str() == Some("weights") {
                continue;
            }
            let (property, kind, components) = match target["path"].as_str() {
                Some("translation") => (TrackProperty::Translation, "VEC3", 3),
                Some("rotation") => (TrackProperty::Rotation, "VEC4", 4),
                Some("scale") => (TrackProperty::Scale, "VEC3", 3),
                _ => return Err("Unsupported animation target path".into()),
            };
            let sampler = *samplers
                .get(number(&channel["sampler"], "sampler")?)
                .ok_or("Missing animation sampler")?;
            let mode = match sampler["interpolation"].as_str().unwrap_or("LINEAR") {
                "STEP" => Interpolation::Step,
                "LINEAR" => Interpolation::Linear,
                "CUBICSPLINE" => Interpolation::Cubic,
                _ => return Err("Unsupported interpolation".into()),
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
                kind,
                components,
                &[5126],
            )?;
            let factor = if mode == Interpolation::Cubic { 3 } else { 1 };
            if values.count != times.count * factor {
                return Err("Animation output count mismatch".into());
            }
            let mut keys = Vec::with_capacity(times.count);
            for i in 0..times.count {
                let time = float_vector(&times, i, 1)?[0];
                let mut key = Keyframe::new(
                    time,
                    float_vector(&values, i * factor + usize::from(factor == 3), components)?,
                );
                if factor == 3 {
                    key.incoming = float_vector(&values, i * 3, components)?;
                    key.outgoing = float_vector(&values, i * 3 + 2, components)?;
                }
                keys.push(key);
            }
            tracks.push(AnimationTrack::new(joint, property, mode, keys)?);
        }
        if !tracks.is_empty() {
            clip_indices.push(index);
            clips.push(AnimationClip::new(
                anim["name"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Animation {index}")),
                skeleton.joints().len(),
                tracks,
            )?);
        }
    }
    Ok(ImportedRig {
        skeleton,
        clips,
        clip_indices,
        skin_joints,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_linear_animation_channels() {
        let doc = json::parse(
            r#"{
          "nodes":[{"name":"root"}],"skins":[{"joints":[0]}],
          "buffers":[{"byteLength":32}],
          "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":8},
                         {"buffer":0,"byteOffset":8,"byteLength":24}],
          "accessors":[{"bufferView":0,"componentType":5126,"count":2,"type":"SCALAR"},
                       {"bufferView":1,"componentType":5126,"count":2,"type":"VEC3"}],
          "animations":[{"samplers":[{"input":0,"output":1}],
                         "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}}]}]
        }"#,
        )
        .unwrap();
        let bytes: Vec<_> = [0_f32, 2., 0., 0., 0., 4., 0., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let rig = import_rig(&doc, &[bytes], 0).unwrap();
        assert_eq!(rig.clips.len(), 1);
        assert_eq!(
            rig.clips[0].sample(&rig.skeleton, 1.).unwrap()[0].translation,
            [2., 0., 0.]
        );
    }
    #[test]
    fn imports_hierarchy_without_animation_and_identity_bind() {
        let doc = json::parse(r#"{"nodes":[{"name":"root","children":[1]},{"translation":[1,0,0]}],"skins":[{"joints":[1]}]}"#).unwrap();
        let rig = import_rig(&doc, &[], 0).unwrap();
        assert_eq!(rig.skin_joints, vec![1]);
        assert_eq!(rig.skeleton.joints()[1].parent, Some(0));
        assert_eq!(
            rig.skeleton
                .skin_matrices(&rig.skeleton.rest_pose())
                .unwrap()[1]
                .translation,
            [1., 0., 0.]
        );
    }
    #[test]
    fn rejects_cyclic_skin_nodes() {
        let doc = json::parse(
            r#"{"nodes":[{"children":[1]},{"children":[0]}],"skins":[{"joints":[0]}]}"#,
        )
        .unwrap();
        assert!(import_rig(&doc, &[], 0).is_err());
    }
}
