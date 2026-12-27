//! Static glTF import into independently usable mesh sections.
use super::{
    append_mesh_selected, array, finish_geometry, load_buffers_owned, read_model_document,
    source_name, visit_static_meshes, Geometry, SourceFiles, MAX_TRIANGLES, MAX_VERTICES,
};
use gana_core::MeshAsset;
use std::{collections::HashMap, path::Path};

fn empty_section(source: &Geometry) -> Geometry {
    Geometry {
        materials: source.materials.clone(),
        textures: source.textures.clone(),
        material_textures: source.material_textures.clone(),
        normal_textures: source.normal_textures.clone(),
        metallic_roughness_textures: source.metallic_roughness_textures.clone(),
        surface_textures: source.surface_textures.clone(),
        has_vertex_normals: source.has_vertex_normals,
        ..Default::default()
    }
}

// Preserve triangle order and material slots. Vertices shared across section
// boundaries are copied, including their UVs and imported normals.
pub(super) fn partition_geometry(
    source: &Geometry,
    vertex_limit: usize,
    triangle_limit: usize,
    mut emit: impl FnMut(Geometry) -> Result<(), String>,
) -> Result<(), String> {
    if vertex_limit < 3 || triangle_limit == 0 {
        return Err("Invalid mesh section budget".into());
    }
    let mut section = empty_section(source);
    let mut remap = HashMap::<u32, u32>::new();
    for (triangle, &slot) in source.triangles.iter().zip(&source.slots) {
        let missing = triangle
            .iter()
            .filter(|index| !remap.contains_key(index))
            .count();
        if !section.triangles.is_empty()
            && (section.vertices.len() + missing > vertex_limit
                || section.triangles.len() >= triangle_limit)
        {
            emit(section)?;
            section = empty_section(source);
            remap.clear();
        }
        let mut indices = [0; 3];
        for (out, &index) in indices.iter_mut().zip(triangle) {
            *out = if let Some(&mapped) = remap.get(&index) {
                mapped
            } else {
                let mapped = section.vertices.len() as u32;
                let i = index as usize;
                section.vertices.push(source.vertices[i]);
                section.texcoords.push(source.texcoords[i]);
                if source.has_vertex_normals {
                    section.vertex_normals.push(source.vertex_normals[i]);
                }
                remap.insert(index, mapped);
                mapped
            };
        }
        section.triangles.push(indices);
        section.slots.push(slot);
    }
    if !section.triangles.is_empty() {
        emit(section)?;
    }
    Ok(())
}

/// Import sections while checking that the source and dependencies remain stable.
pub fn import_gltf_sections_snapshot(path: &Path) -> Result<(Vec<MeshAsset>, String), String> {
    let fingerprint = crate::model_fingerprint(path)?;
    let sections = import_gltf_sections(path)?;
    if crate::model_fingerprint(path)? != fingerprint {
        return Err("Model or dependency changed during section import; retry".into());
    }
    Ok((sections, fingerprint))
}

/// Import static model sections using the source format's importer.
pub fn import_model_sections(path: &Path) -> Result<Vec<MeshAsset>, String> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("gltf" | "glb") => import_gltf_sections(path),
        Some("obj") => super::obj::import_obj_sections(path),
        _ => Err("Choose a glTF, GLB or OBJ file".into()),
    }
}

/// Check source and dependency stability around a section import.
pub fn import_model_sections_snapshot(path: &Path) -> Result<(Vec<MeshAsset>, String), String> {
    let fingerprint = crate::model_fingerprint(path)?;
    let sections = import_model_sections(path)?;
    if crate::model_fingerprint(path)? != fingerprint {
        return Err("Model or dependency changed during section import; retry".into());
    }
    Ok((sections, fingerprint))
}

/// Import a static glTF or GLB as independently usable mesh assets.
/// Each primitive is partitioned into engine-sized sections with transforms baked in.
pub fn import_gltf_sections(path: &Path) -> Result<Vec<MeshAsset>, String> {
    let (doc, bin) = read_model_document(path, true)?;
    let files = SourceFiles::Live(path.parent().unwrap_or_else(|| Path::new(".")));
    let buffers = load_buffers_owned(&doc, bin, files)?;
    let mut assets = Vec::new();
    let name = source_name(path);
    visit_static_meshes(&doc, |index, world| {
        let mesh = &doc["meshes"][index];
        if mesh.is_null() {
            return Err("Missing mesh".into());
        }
        let count = array(&mesh["primitives"], "mesh primitives")?.len();
        for primitive in 0..count {
            let mut geometry = Geometry::default();
            append_mesh_selected(
                &doc,
                &buffers,
                index,
                world,
                &mut geometry,
                files,
                false,
                Some(primitive),
                true,
            )?;
            partition_geometry(&geometry, MAX_VERTICES, MAX_TRIANGLES, |section| {
                if assets.len() >= 100_000 {
                    return Err("Mesh sections exceed the scene object limit".into());
                }
                let section_name = format!("{} section {}", name, assets.len() + 1);
                assets.push(finish_geometry(section, section_name)?);
                Ok(())
            })?;
        }
        Ok(())
    })?;
    if assets.is_empty() {
        return Err("No static triangles found".into());
    }
    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Material, Texture};

    #[test]
    fn partitions_preserve_triangle_order_attributes_and_materials() {
        let source = Geometry {
            vertices: vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [1., 1., 0.],
                [2., 1., 0.],
            ],
            triangles: vec![[0, 1, 2], [1, 3, 2], [1, 4, 3]],
            slots: vec![0, 1, 0],
            materials: vec![Material::default(), Material::gltf_default()],
            texcoords: vec![[0., 0.], [1., 0.], [0., 1.], [1., 1.], [2., 1.]],
            vertex_normals: vec![[0., 0., 1.]; 5],
            has_vertex_normals: true,
            textures: vec![Texture::new(1, 1, vec![255; 4]).unwrap()],
            material_textures: vec![Some(0), None],
            normal_textures: vec![None; 2],
            metallic_roughness_textures: vec![None; 2],
            surface_textures: vec![Default::default(); 2],
            ..Default::default()
        };
        let mut sections = Vec::new();
        partition_geometry(&source, 4, 2, |section| {
            sections.push(section);
            Ok(())
        })
        .unwrap();
        assert_eq!(sections.len(), 2);
        let mut triangles = Vec::new();
        let mut slots = Vec::new();
        for section in sections {
            assert!(section.vertices.len() <= 4);
            assert!(section.triangles.len() <= 2);
            assert_eq!(section.textures, source.textures);
            assert_eq!(section.material_textures, source.material_textures);
            for t in &section.triangles {
                triangles.push(t.map(|i| section.vertices[i as usize]));
            }
            slots.extend_from_slice(&section.slots);
            for (position, uv) in section.vertices.iter().zip(&section.texcoords) {
                let i = source.vertices.iter().position(|p| p == position).unwrap();
                assert_eq!(*uv, source.texcoords[i]);
            }
            assert!(section.vertex_normals.iter().all(|n| *n == [0., 0., 1.]));
            finish_geometry(section, "Section".into()).unwrap();
        }
        let expected: Vec<_> = source
            .triangles
            .iter()
            .map(|t| t.map(|i| source.vertices[i as usize]))
            .collect();
        assert_eq!(triangles, expected);
        assert_eq!(slots, source.slots);
        assert!(partition_geometry(&source, 2, 1, |_| Ok(())).is_err());
    }
}
