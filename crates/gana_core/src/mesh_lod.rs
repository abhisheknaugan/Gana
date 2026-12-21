use crate::Mesh;
use std::collections::{HashMap, HashSet};

/// Counts from a generated static mesh level of detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshLodReport {
    pub source_triangles: usize,
    pub result_triangles: usize,
    pub source_vertices: usize,
    pub result_vertices: usize,
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

fn normal(points: [[f32; 3]; 3]) -> [f64; 3] {
    let [a, b, c] = points.map(|p| p.map(f64::from));
    let u: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let v: [f64; 3] = std::array::from_fn(|i| c[i] - a[i]);
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

impl Mesh {
    /// Generate a conservative static LOD by clustering vertices in a spatial grid.
    /// Boundaries, material edges and coincident split vertices are locked. A larger
    /// cell count retains more detail. Rejects results that flip surviving faces.
    pub fn generate_lod(&self, cells: u32) -> Result<(Self, MeshLodReport), String> {
        if !(1..=1024).contains(&cells) {
            return Err("LOD grid size must be between 1 and 1024".into());
        }
        let vertices = self.vertices();
        let triangles = self.triangles();
        let mut parents: Vec<usize> = (0..vertices.len()).collect();
        let mut edges = HashMap::<(u32, u32), (usize, u32, bool)>::new();
        for (t, tri) in triangles.iter().enumerate() {
            let material = self.triangle_materials().get(t).copied().unwrap_or(0);
            for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                let ra = root(&mut parents, a as usize);
                let rb = root(&mut parents, b as usize);
                parents[ra.max(rb)] = ra.min(rb);
                let key = (a.min(b), a.max(b));
                let entry = edges.entry(key).or_insert((0, material, false));
                entry.0 += 1;
                entry.2 |= entry.1 != material;
            }
        }
        let mut locked = vec![false; vertices.len()];
        for ((a, b), (count, _, material_edge)) in edges {
            if count != 2 || material_edge {
                locked[a as usize] = true;
                locked[b as usize] = true;
            }
        }
        // Coincident vertices often carry different UVs or normals at a seam.
        let mut positions = HashMap::<[u32; 3], usize>::new();
        for (i, p) in vertices.iter().enumerate() {
            let key = p.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
            if let Some(&other) = positions.get(&key) {
                locked[i] = true;
                locked[other] = true;
            } else {
                positions.insert(key, i);
            }
        }
        let bounds = self.bounds();
        let mut clusters = HashMap::<(usize, [u32; 3]), usize>::new();
        let mut remap = vec![0; vertices.len()];
        for (i, p) in vertices.iter().enumerate() {
            if locked[i] {
                remap[i] = i;
                continue;
            }
            let cell = std::array::from_fn(|axis| {
                let span = f64::from(bounds[1][axis]) - f64::from(bounds[0][axis]);
                if span == 0.0 {
                    0
                } else {
                    (((f64::from(p[axis]) - f64::from(bounds[0][axis])) / span * f64::from(cells))
                        as u32)
                        .min(cells - 1)
                }
            });
            let component = root(&mut parents, i);
            remap[i] = *clusters.entry((component, cell)).or_insert(i);
        }
        let mut result_triangles = Vec::new();
        let mut slots = Vec::new();
        let mut seen = HashSet::new();
        for (t, tri) in triangles.iter().enumerate() {
            let mapped = tri.map(|v| remap[v as usize]);
            if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[2] == mapped[0] {
                continue;
            }
            let before = normal(tri.map(|v| vertices[v as usize]));
            let after = normal(mapped.map(|v| vertices[v]));
            let dot: f64 = before.iter().zip(after).map(|(a, b)| a * b).sum();
            if dot <= 0.0 {
                return Err("LOD would flip or flatten a face; use a finer grid".into());
            }
            let mut sorted = mapped;
            sorted.sort_unstable();
            let slot = self.triangle_materials().get(t).copied().unwrap_or(0);
            if !seen.insert((sorted, slot)) {
                continue;
            }
            result_triangles.push(mapped);
            slots.push(slot);
        }
        if result_triangles.is_empty() || result_triangles.len() >= triangles.len() {
            return Err("Grid did not reduce the mesh; try a coarser grid".into());
        }
        let mut indices = HashMap::new();
        let mut used = Vec::new();
        let result_triangles: Vec<[u32; 3]> = result_triangles
            .into_iter()
            .map(|tri| {
                tri.map(|v| {
                    *indices.entry(v).or_insert_with(|| {
                        used.push(v);
                        (used.len() - 1) as u32
                    })
                })
            })
            .collect();
        let report = MeshLodReport {
            source_triangles: triangles.len(),
            result_triangles: result_triangles.len(),
            source_vertices: vertices.len(),
            result_vertices: used.len(),
        };
        let mut mesh = Mesh::new(
            used.iter().map(|&i| vertices[i]).collect(),
            result_triangles,
        )?;
        if !self.materials().is_empty() {
            mesh = mesh.with_materials(self.materials().to_vec(), slots)?;
        }
        if !self.textures().is_empty() {
            mesh = mesh.with_textures(
                used.iter().map(|&i| self.texcoords()[i]).collect(),
                self.textures().to_vec(),
                self.material_textures().to_vec(),
            )?;
            if !self.normal_textures().is_empty() {
                mesh = mesh.with_normal_textures(self.normal_textures().to_vec())?;
            }
            if !self.metallic_roughness_textures().is_empty() {
                mesh = mesh.with_metallic_roughness_textures(
                    self.metallic_roughness_textures().to_vec(),
                )?;
            }
            if !self.surface_textures().is_empty() {
                mesh = mesh.with_surface_textures(self.surface_textures().to_vec())?;
            }
        }
        if !self.vertex_normals().is_empty() {
            mesh =
                mesh.with_vertex_normals(used.iter().map(|&i| self.vertex_normals()[i]).collect())?;
        }
        Ok((mesh, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Material, Texture};

    fn grid() -> Mesh {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for y in 0..=20 {
            for x in 0..=20 {
                vertices.push([x as f32, y as f32, 0.]);
            }
        }
        for y in 0..20 {
            for x in 0..20 {
                let a = y * 21 + x;
                triangles.extend([[a, a + 1, a + 21], [a + 1, a + 22, a + 21]]);
            }
        }
        Mesh::new(vertices, triangles).unwrap()
    }

    #[test]
    fn reduces_deterministically_and_keeps_boundary() {
        let source = grid();
        let (lod, report) = source.generate_lod(5).unwrap();
        assert!(report.result_triangles < report.source_triangles);
        assert_eq!(lod, source.generate_lod(5).unwrap().0);
        for i in 0..=20 {
            for p in [
                [i as f32, 0., 0.],
                [i as f32, 20., 0.],
                [0., i as f32, 0.],
                [20., i as f32, 0.],
            ] {
                assert!(lod.vertices().contains(&p));
            }
        }
        assert!(source.generate_lod(0).is_err());
        assert!(source.generate_lod(1025).is_err());
        assert!(source.generate_lod(1024).is_err());
    }

    #[test]
    fn retains_materials_uvs_and_normals() {
        let source = grid();
        let count = source.triangles().len();
        let uv = source
            .vertices()
            .iter()
            .map(|p| [p[0] / 20., p[1] / 20.])
            .collect();
        let normals = vec![[0., 0., 1.]; source.vertices().len()];
        let source = source
            .with_materials(vec![Material::default()], vec![0; count])
            .unwrap()
            .with_textures(
                uv,
                vec![Texture::new(1, 1, vec![255, 255, 255, 255]).unwrap()],
                vec![Some(0)],
            )
            .unwrap()
            .with_surface_textures(vec![crate::SurfaceTextures {
                emissive: Some(0),
                occlusion: Some(crate::OcclusionTexture {
                    texture: 0,
                    strength: 0.5,
                }),
            }])
            .unwrap()
            .with_vertex_normals(normals)
            .unwrap();
        let (lod, _) = source.generate_lod(5).unwrap();
        assert_eq!(lod.materials(), source.materials());
        assert_eq!(lod.textures(), source.textures());
        assert_eq!(lod.material_textures(), &[Some(0)]);
        assert_eq!(lod.surface_textures(), source.surface_textures());
        assert_eq!(lod.triangle_materials().len(), lod.triangles().len());
        for (p, uv) in lod.vertices().iter().zip(lod.texcoords()) {
            assert_eq!(*uv, [p[0] / 20., p[1] / 20.]);
        }
        assert!(lod.vertex_normals().iter().all(|n| *n == [0., 0., 1.]));
    }
}
