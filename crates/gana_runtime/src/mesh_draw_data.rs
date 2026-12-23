//! Indexed geometry prepared for instanced rendering.
use gana_core::Mesh;
use std::collections::BTreeMap;

/// Position, normal and UV in that order.
pub const MESH_VERTEX_FLOATS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshDrawRange {
    pub material: Option<u32>,
    /// Offset and count in indices, not bytes.
    pub first_index: usize,
    pub index_count: usize,
}

/// Owned upload data. Material groups preserve triangle order within each slot.
#[derive(Clone, Debug)]
pub struct MeshDrawData {
    vertices: Vec<f32>,
    indices: Vec<u32>,
    ranges: Vec<MeshDrawRange>,
}

impl MeshDrawData {
    pub fn from_mesh(mesh: &Mesh) -> Result<Self, String> {
        let normals = mesh.smooth_normals();
        let mut vertices = Vec::with_capacity(mesh.vertices().len() * MESH_VERTEX_FLOATS);
        for (i, position) in mesh.vertices().iter().enumerate() {
            let uv = mesh.texcoords().get(i).copied().unwrap_or([0.; 2]);
            vertices.extend(
                position
                    .iter()
                    .chain(normals[i].iter())
                    .chain(uv.iter())
                    .copied(),
            );
        }
        if vertices.iter().any(|v| !v.is_finite()) {
            return Err("Nonfinite mesh vertex".into());
        }
        let mut groups = BTreeMap::<Option<u32>, Vec<u32>>::new();
        for (i, triangle) in mesh.triangles().iter().enumerate() {
            let slot = mesh.triangle_materials().get(i).copied();
            groups.entry(slot).or_default().extend(triangle);
        }
        let mut indices = Vec::with_capacity(mesh.triangles().len() * 3);
        let mut ranges = Vec::with_capacity(groups.len());
        for (material, group) in groups {
            ranges.push(MeshDrawRange {
                material,
                first_index: indices.len(),
                index_count: group.len(),
            });
            indices.extend(group);
        }
        Ok(Self {
            vertices,
            indices,
            ranges,
        })
    }

    pub fn vertices(&self) -> &[f32] {
        &self.vertices
    }
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }
    pub fn ranges(&self) -> &[MeshDrawRange] {
        &self.ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Material;

    #[test]
    fn packs_vertices_and_groups_material_indices() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2], [2, 1, 0], [1, 2, 0]],
        )
        .unwrap()
        .with_materials(vec![Material::default(); 2], vec![1, 0, 1])
        .unwrap();
        let data = MeshDrawData::from_mesh(&mesh).unwrap();
        assert_eq!(data.vertices().len(), 3 * MESH_VERTEX_FLOATS);
        assert_eq!(&data.vertices()[..3], &[0., 0., 0.]);
        assert_eq!(&data.vertices()[6..8], &[0., 0.]);
        assert_eq!(data.indices(), &[2, 1, 0, 0, 1, 2, 1, 2, 0]);
        assert_eq!(
            data.ranges(),
            &[
                MeshDrawRange {
                    material: Some(0),
                    first_index: 0,
                    index_count: 3
                },
                MeshDrawRange {
                    material: Some(1),
                    first_index: 3,
                    index_count: 6
                },
            ]
        );
    }

    #[test]
    fn unassigned_mesh_has_one_default_range() {
        let mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        let data = MeshDrawData::from_mesh(&mesh).unwrap();
        assert_eq!(data.ranges()[0].material, None);
        assert_eq!(data.indices(), &[0, 1, 2]);
    }
}
