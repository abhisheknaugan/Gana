//! CPU-side terrain tiles for a future streaming renderer.
use super::HeightField;
use crate::Mesh;

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainChunkGrid {
    width: usize,
    depth: usize,
    cells: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainChunk {
    pub coordinate: [usize; 2],
    pub lod: u32,
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
}

impl TerrainChunk {
    /// Build geometry only. The renderer owns shared terrain materials and textures.
    pub fn geometry(&self) -> Result<Mesh, String> {
        Mesh::new(self.vertices.clone(), self.triangles.clone())?
            .with_vertex_normals(self.normals.clone())
    }
}

impl TerrainChunkGrid {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        if !(4..=128).contains(&cells) || !cells.is_power_of_two() {
            return Err("Terrain chunk size must be a power of two from 4 to 128".into());
        }
        let (width, depth, _) = field.dimensions();
        Ok(Self {
            width,
            depth,
            cells,
        })
    }

    pub fn dimensions(&self) -> [usize; 2] {
        [
            (self.width - 1).div_ceil(self.cells),
            (self.depth - 1).div_ceil(self.cells),
        ]
    }

    pub fn coordinates(&self) -> impl Iterator<Item = [usize; 2]> {
        let [nx, nz] = self.dimensions();
        (0..nz).flat_map(move |z| (0..nx).map(move |x| [x, z]))
    }

    fn range(&self, [x, z]: [usize; 2]) -> Option<[[usize; 2]; 2]> {
        let [nx, nz] = self.dimensions();
        if x >= nx || z >= nz {
            return None;
        }
        let start = [x * self.cells, z * self.cells];
        Some([
            start,
            [
                (start[0] + self.cells).min(self.width - 1),
                (start[1] + self.cells).min(self.depth - 1),
            ],
        ])
    }

    pub fn max_lod(&self) -> u32 {
        self.cells.ilog2()
    }

    /// Include neighboring tiles when an edit changes edge normals.
    pub fn affected(&self, bounds: [[usize; 2]; 2]) -> Vec<[usize; 2]> {
        if bounds[0][0] > bounds[1][0]
            || bounds[0][1] > bounds[1][1]
            || bounds[0][0] >= self.width
            || bounds[0][1] >= self.depth
        {
            return Vec::new();
        }
        let min = bounds[0].map(|v| v.saturating_sub(1));
        let max = bounds[1].map(|v| v.saturating_add(1));
        self.coordinates()
            .filter(|&coord| {
                let [a, b] = self.range(coord).unwrap();
                (0..2).all(|i| a[i] <= max[i] && b[i] >= min[i])
            })
            .collect()
    }

    /// Choose a distance band with a 10% dead band to reduce LOD switching.
    pub fn distance_lod(&self, distance: f32, spacing: f32, previous: u32) -> u32 {
        if !distance.is_finite() || !spacing.is_finite() || spacing <= 0. {
            return 0;
        }
        let mut lod = previous.min(self.max_lod());
        let base = self.cells as f32 * spacing * 2.;
        while lod < self.max_lod() && distance > base * 2f32.powi(lod as i32) * 1.1 {
            lod += 1;
        }
        while lod > 0 && distance < base * 2f32.powi(lod as i32 - 1) * 0.9 {
            lod -= 1;
        }
        lod
    }

    pub fn build(
        &self,
        field: &HeightField,
        coordinate: [usize; 2],
        lod: u32,
    ) -> Result<TerrainChunk, String> {
        let (width, depth, spacing) = field.dimensions();
        if (width, depth) != (self.width, self.depth) || lod > self.max_lod() {
            return Err("Terrain chunk dimensions or LOD do not match".into());
        }
        let [start, end] = self.range(coordinate).ok_or("Invalid terrain chunk")?;
        let axis = |a: usize, b: usize| {
            let mut samples: Vec<_> = (a..b).step_by(1 << lod).collect();
            samples.push(b);
            samples
        };
        let xs = axis(start[0], end[0]);
        let zs = axis(start[1], end[1]);
        let mut chunk = TerrainChunk {
            coordinate,
            lod,
            vertices: Vec::new(),
            normals: Vec::new(),
            uv: Vec::new(),
            triangles: Vec::new(),
        };
        for &z in &zs {
            for &x in &xs {
                chunk.vertices.push(field.grid_position(x, z));
                let (lx, rx) = (x.saturating_sub(1), (x + 1).min(width - 1));
                let (bz, fz) = (z.saturating_sub(1), (z + 1).min(depth - 1));
                let h = field.heights();
                let dx = (h[z * width + rx] - h[z * width + lx]) / ((rx - lx) as f32 * spacing);
                let dz = (h[fz * width + x] - h[bz * width + x]) / ((fz - bz) as f32 * spacing);
                let length = (dx * dx + 1. + dz * dz).sqrt();
                chunk
                    .normals
                    .push([-dx / length, 1. / length, -dz / length]);
                chunk.uv.push([
                    (x as f32 * 255. / (width - 1) as f32 + 0.5) / 256.,
                    (z as f32 * 255. / (depth - 1) as f32 + 0.5) / 256.,
                ]);
            }
        }
        let (nx, nz) = (xs.len(), zs.len());
        for z in 0..nz - 1 {
            for x in 0..nx - 1 {
                let a = (z * nx + x) as u32;
                let c = a + nx as u32;
                chunk.triangles.extend([[a, c, a + 1], [a + 1, c, c + 1]]);
            }
        }
        // Duplicate the perimeter into a downward skirt to cover mixed LOD seams.
        let edge: Vec<usize> = (0..nx)
            .chain((1..nz).map(|z| z * nx + nx - 1))
            .chain((0..nx - 1).rev().map(|x| (nz - 1) * nx + x))
            .chain((1..nz - 1).rev().map(|z| z * nx))
            .collect();
        let skirt = chunk.vertices.len() as u32;
        for &i in &edge {
            let mut p = chunk.vertices[i];
            p[1] -= spacing * (1u32 << lod) as f32 * 2.;
            chunk.vertices.push(p);
            chunk.normals.push(chunk.normals[i]);
            chunk.uv.push(chunk.uv[i]);
        }
        for i in 0..edge.len() {
            let next = (i + 1) % edge.len();
            let (a, b, c, d) = (
                edge[i] as u32,
                edge[next] as u32,
                skirt + i as u32,
                skirt + next as u32,
            );
            chunk.triangles.extend([[a, b, c], [b, d, c]]);
        }
        Ok(chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_chunks_cover_edges_and_reduce_geometry() {
        let field = HeightField::new(70, 35, 1., vec![0.; 70 * 35]).unwrap();
        let grid = TerrainChunkGrid::new(&field, 32).unwrap();
        assert_eq!(grid.dimensions(), [3, 2]);
        assert_eq!(grid.coordinates().count(), 6);
        let full = grid.build(&field, [0, 0], 0).unwrap();
        let coarse = grid.build(&field, [0, 0], 3).unwrap();
        assert!(coarse.triangles.len() < full.triangles.len());
        assert_eq!(full.vertices.len(), full.normals.len());
        assert_eq!(full.vertices.len(), full.uv.len());
        assert!(full.geometry().is_ok());
        let edge = grid.build(&field, [2, 1], 5).unwrap();
        assert!(edge.vertices.iter().any(|p| p[0] == 34.5 && p[2] == 17.));
        assert!(grid.build(&field, [3, 0], 0).is_err());
        assert!(grid.build(&field, [0, 0], 6).is_err());
        assert!(TerrainChunkGrid::new(&field, 30).is_err());
    }

    #[test]
    fn terrain_chunk_edits_and_lod_hysteresis_include_boundaries() {
        let field = HeightField::new(65, 65, 1., vec![0.; 65 * 65]).unwrap();
        let grid = TerrainChunkGrid::new(&field, 32).unwrap();
        assert_eq!(grid.affected([[32, 32], [32, 32]]).len(), 4);
        assert!(grid.affected([[65, 0], [66, 1]]).is_empty());
        assert_eq!(grid.distance_lod(64., 1., 0), 0);
        assert_eq!(grid.distance_lod(70., 1., 0), 0);
        assert_eq!(grid.distance_lod(72., 1., 0), 1);
        assert_eq!(grid.distance_lod(64., 1., 1), 1);
        assert_eq!(grid.distance_lod(57., 1., 1), 0);
    }
}
