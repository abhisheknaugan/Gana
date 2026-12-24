//! CPU-side terrain tiles for a future streaming renderer.
use super::HeightField;
use crate::{Material, Mesh, MeshAsset, NormalTexture, Texture};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainChunkGrid {
    width: usize,
    depth: usize,
    spacing: f32,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerrainChunkUpdate {
    pub built: usize,
    pub removed: usize,
    pub retained: usize,
}

/// Material data shared by chunks from one heightfield.
pub struct TerrainSurface {
    materials: Vec<Material>,
    textures: Vec<Texture>,
    material_textures: Vec<Option<u32>>,
    normal_textures: Vec<Option<NormalTexture>>,
    metallic_roughness_textures: Vec<Option<u32>>,
}

/// Retains renderable CPU meshes for nearby terrain chunks.
pub struct TerrainRenderCache {
    chunks: TerrainChunkCache,
    surface: TerrainSurface,
    meshes: BTreeMap<[usize; 2], (u32, MeshAsset)>,
}

impl TerrainRenderCache {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        Ok(Self {
            chunks: TerrainChunkCache::new(field, cells)?,
            surface: TerrainSurface::new(field)?,
            meshes: BTreeMap::new(),
        })
    }

    pub fn meshes(&self) -> impl Iterator<Item = ([usize; 2], &Mesh)> {
        self.meshes
            .iter()
            .map(|(&coord, (_, asset))| (coord, asset.mesh.as_ref()))
    }

    pub fn assets(&self) -> impl Iterator<Item = ([usize; 2], &MeshAsset)> {
        self.meshes
            .iter()
            .map(|(&coord, (_, asset))| (coord, asset))
    }

    /// Set surface_changed after painting or changing layer textures.
    pub fn update(
        &mut self,
        field: &HeightField,
        camera: [f32; 3],
        radius: f32,
        dirty: Option<[[usize; 2]; 2]>,
        surface_changed: bool,
    ) -> Result<TerrainChunkUpdate, String> {
        let dirty = if surface_changed {
            let (width, depth, _) = field.dimensions();
            Some([[0, 0], [width - 1, depth - 1]])
        } else {
            dirty
        };
        let dirty_chunks: HashSet<_> = dirty
            .into_iter()
            .flat_map(|bounds| self.chunks.grid().affected(bounds))
            .collect();
        let next_surface = if surface_changed {
            Some(TerrainSurface::new(field)?)
        } else {
            None
        };
        self.chunks.update(field, camera, radius, dirty)?;
        let surface = next_surface.as_ref().unwrap_or(&self.surface);
        let mut rebuilt = Vec::new();
        for chunk in self.chunks.chunks() {
            if surface_changed
                || dirty_chunks.contains(&chunk.coordinate)
                || self
                    .meshes
                    .get(&chunk.coordinate)
                    .is_none_or(|(lod, _)| *lod != chunk.lod)
            {
                let asset = MeshAsset::new(
                    format!(
                        "Terrain chunk {}, {}",
                        chunk.coordinate[0], chunk.coordinate[1]
                    ),
                    chunk.render_mesh(surface)?,
                )?;
                rebuilt.push((chunk.coordinate, (chunk.lod, asset)));
            }
        }
        let old_count = self.meshes.len();
        let active: HashSet<_> = self.chunks.chunks().map(|chunk| chunk.coordinate).collect();
        self.meshes.retain(|coord, _| active.contains(coord));
        let removed = old_count - self.meshes.len();
        let built = rebuilt.len();
        self.meshes.extend(rebuilt);
        if let Some(surface) = next_surface {
            self.surface = surface;
        }
        Ok(TerrainChunkUpdate {
            built,
            removed,
            retained: self.meshes.len() - built,
        })
    }
}

impl TerrainSurface {
    pub fn new(field: &HeightField) -> Result<Self, String> {
        let mesh = field.to_mesh()?;
        Ok(Self {
            materials: mesh.materials().to_vec(),
            textures: mesh.textures().to_vec(),
            material_textures: mesh.material_textures().to_vec(),
            normal_textures: mesh.normal_textures().to_vec(),
            metallic_roughness_textures: mesh.metallic_roughness_textures().to_vec(),
        })
    }
}

/// Keeps nearby CPU tiles alive between camera updates.
pub struct TerrainChunkCache {
    grid: TerrainChunkGrid,
    chunks: HashMap<[usize; 2], TerrainChunk>,
}

impl TerrainChunkCache {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        Ok(Self {
            grid: TerrainChunkGrid::new(field, cells)?,
            chunks: HashMap::new(),
        })
    }

    pub fn grid(&self) -> &TerrainChunkGrid {
        &self.grid
    }

    pub fn chunks(&self) -> impl Iterator<Item = &TerrainChunk> {
        self.chunks.values()
    }

    /// Camera and radius are in heightfield-local units. Dirty bounds use sample indices.
    pub fn update(
        &mut self,
        field: &HeightField,
        camera: [f32; 3],
        radius: f32,
        dirty: Option<[[usize; 2]; 2]>,
    ) -> Result<TerrainChunkUpdate, String> {
        let (width, depth, spacing) = field.dimensions();
        if (width, depth, spacing) != (self.grid.width, self.grid.depth, self.grid.spacing)
            || !camera.iter().all(|v| v.is_finite())
            || !radius.is_finite()
            || radius <= 0.
        {
            return Err("Invalid terrain cache dimensions or view".into());
        }
        let dirty: HashSet<_> = dirty
            .into_iter()
            .flat_map(|b| self.grid.affected(b))
            .collect();
        let mut keep = HashSet::new();
        let mut rebuilt = Vec::new();
        for coord in self.grid.coordinates() {
            let [a, b] = self.grid.range(coord).unwrap();
            let mut distance_sq = 0.;
            for (axis, size) in [(0, width), (1, depth)] {
                let min = (a[axis] as f32 - (size - 1) as f32 * 0.5) * spacing;
                let max = (b[axis] as f32 - (size - 1) as f32 * 0.5) * spacing;
                let value = camera[axis * 2];
                distance_sq += (value - value.clamp(min, max)).powi(2);
            }
            let distance = distance_sq.sqrt();
            let previous = self.chunks.get(&coord);
            let limit = if previous.is_some() {
                radius * 1.1
            } else {
                radius
            };
            if distance > limit {
                continue;
            }
            keep.insert(coord);
            let lod = self
                .grid
                .distance_lod(distance, spacing, previous.map_or(0, |c| c.lod));
            if previous.is_none_or(|c| c.lod != lod) || dirty.contains(&coord) {
                rebuilt.push((coord, self.grid.build(field, coord, lod)?));
            }
        }
        let old_count = self.chunks.len();
        self.chunks.retain(|coord, _| keep.contains(coord));
        let removed = old_count - self.chunks.len();
        let built = rebuilt.len();
        let retained = keep.len() - built;
        self.chunks.extend(rebuilt);
        Ok(TerrainChunkUpdate {
            built,
            removed,
            retained,
        })
    }
}

impl TerrainChunk {
    /// Build geometry only. The renderer owns shared terrain materials and textures.
    pub fn geometry(&self) -> Result<Mesh, String> {
        Mesh::new(self.vertices.clone(), self.triangles.clone())?
            .with_vertex_normals(self.normals.clone())
    }

    /// Attach the shared heightfield surface using the chunk's global UVs.
    pub fn render_mesh(&self, surface: &TerrainSurface) -> Result<Mesh, String> {
        let mut mesh = self.geometry()?;
        if !surface.materials.is_empty() {
            let count = mesh.triangles().len();
            mesh = mesh.with_materials(surface.materials.clone(), vec![0; count])?;
        }
        if !surface.textures.is_empty() {
            mesh = mesh.with_textures(
                self.uv.clone(),
                surface.textures.clone(),
                surface.material_textures.clone(),
            )?;
        }
        if !surface.normal_textures.is_empty() {
            mesh = mesh.with_normal_textures(surface.normal_textures.clone())?;
        }
        if !surface.metallic_roughness_textures.is_empty() {
            mesh =
                mesh.with_metallic_roughness_textures(surface.metallic_roughness_textures.clone())?;
        }
        Ok(mesh)
    }
}

impl TerrainChunkGrid {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        if !(4..=128).contains(&cells) || !cells.is_power_of_two() {
            return Err("Terrain chunk size must be a power of two from 4 to 128".into());
        }
        let (width, depth, spacing) = field.dimensions();
        Ok(Self {
            width,
            depth,
            spacing,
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

    /// Maximum height deviation at fine-grid vertices for each chunk LOD.
    /// Recompute after height edits and cache the result for screen-space selection.
    pub fn lod_errors(
        &self,
        field: &HeightField,
        coordinate: [usize; 2],
    ) -> Result<Vec<f32>, String> {
        if field.dimensions() != (self.width, self.depth, self.spacing) {
            return Err("Terrain dimensions do not match".into());
        }
        let [start, end] = self.range(coordinate).ok_or("Invalid terrain chunk")?;
        let height = |x, z| field.heights()[z * self.width + x];
        let mut errors = vec![0.; self.max_lod() as usize + 1];
        for lod in 1..=self.max_lod() {
            let step = 1usize << lod;
            let mut error = 0f32;
            for z in start[1]..=end[1] {
                for x in start[0]..=end[0] {
                    let x0 = (start[0] + (x - start[0]) / step * step).min(end[0] - 1);
                    let z0 = (start[1] + (z - start[1]) / step * step).min(end[1] - 1);
                    let x1 = (start[0] + ((x - start[0]) / step + 1) * step).min(end[0]);
                    let z1 = (start[1] + ((z - start[1]) / step + 1) * step).min(end[1]);
                    // At the outer edge use the preceding coarse cell.
                    let x0 = if x == end[0] {
                        start[0] + (x - start[0] - 1) / step * step
                    } else {
                        x0
                    };
                    let z0 = if z == end[1] {
                        start[1] + (z - start[1] - 1) / step * step
                    } else {
                        z0
                    };
                    let tx = (x - x0) as f32 / (x1 - x0) as f32;
                    let tz = (z - z0) as f32 / (z1 - z0) as f32;
                    let (a, b, c, d) = (
                        height(x0, z0),
                        height(x1, z0),
                        height(x0, z1),
                        height(x1, z1),
                    );
                    let interpolated = if tx + tz <= 1. {
                        a + (b - a) * tx + (c - a) * tz
                    } else {
                        d + (c - d) * (1. - tx) + (b - d) * (1. - tz)
                    };
                    error = error.max((height(x, z) - interpolated).abs());
                }
            }
            errors[lod as usize] = error;
        }
        Ok(errors)
    }

    /// Select the coarsest LOD within a projected pixel error, with a 10% dead band.
    pub fn screen_lod(
        &self,
        errors: &[f32],
        distance: f32,
        vertical_fov: f32,
        viewport_height: u32,
        max_pixels: f32,
        previous: u32,
    ) -> Result<u32, String> {
        if errors.len() != self.max_lod() as usize + 1
            || errors.iter().any(|v| !v.is_finite() || *v < 0.)
            || !distance.is_finite()
            || distance < 0.
            || !vertical_fov.is_finite()
            || !(0.001..std::f32::consts::PI).contains(&vertical_fov)
            || viewport_height == 0
            || !max_pixels.is_finite()
            || max_pixels <= 0.
        {
            return Err("Invalid terrain screen LOD settings".into());
        }
        if distance == 0. {
            return Ok(0);
        }
        let focal = viewport_height as f32 / (2. * (vertical_fov * 0.5).tan());
        let mut selected = 0;
        for (lod, &error) in errors.iter().enumerate().skip(1) {
            let threshold = max_pixels * if lod as u32 > previous { 0.9 } else { 1.1 };
            if error * focal / distance <= threshold {
                selected = lod as u32;
            }
        }
        Ok(selected)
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
        if (width, depth, spacing) != (self.width, self.depth, self.spacing) || lod > self.max_lod()
        {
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
        let layered = field.has_layer_maps();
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
                let uv = if layered {
                    [
                        (x as f32 * 255. / (width - 1) as f32 + 0.5) / 256.,
                        (z as f32 * 255. / (depth - 1) as f32 + 0.5) / 256.,
                    ]
                } else {
                    [
                        (x as f32 + 0.5) / width as f32,
                        (z as f32 + 0.5) / depth as f32,
                    ]
                };
                chunk.uv.push(uv);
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
    fn screen_error_lod_preserves_terrain_detail_until_distant() {
        let mut heights = vec![0.; 9 * 9];
        heights[4 * 9 + 3] = 2.;
        let field = HeightField::new(9, 9, 1., heights).unwrap();
        let grid = TerrainChunkGrid::new(&field, 8).unwrap();
        let errors = grid.lod_errors(&field, [0, 0]).unwrap();
        assert_eq!(errors[0], 0.);
        assert!(errors[1] >= 2.);
        assert_eq!(grid.screen_lod(&errors, 1., 1., 1080, 2., 0).unwrap(), 0);
        assert_eq!(
            grid.screen_lod(&errors, 10_000., 1., 1080, 2., 0).unwrap(),
            3
        );
        assert!(grid.screen_lod(&errors, 1., 0., 1080, 2., 0).is_err());
    }

    #[test]
    fn render_cache_retains_meshes_and_refreshes_changed_surfaces() {
        let mut field = HeightField::flat(65, 65, 1., 0.).unwrap();
        let mut cache = TerrainRenderCache::new(&field, 16).unwrap();
        let first = cache.update(&field, [0.; 3], 100., None, false).unwrap();
        assert_eq!(first.built, 16);
        let before = cache.meshes().next().unwrap().1 as *const Mesh;
        let same = cache.update(&field, [0.; 3], 100., None, false).unwrap();
        assert_eq!(same.retained, 16);
        assert_eq!(before, cache.meshes().next().unwrap().1 as *const Mesh);
        field.paint([0., 0.], 4., 1., 1).unwrap();
        let painted = cache.update(&field, [0.; 3], 100., None, true).unwrap();
        assert_eq!(painted.built, 16);
        assert!(cache.meshes().all(|(_, mesh)| !mesh.textures().is_empty()));
        let moved = cache
            .update(&field, [1000., 0., 1000.], 10., None, false)
            .unwrap();
        assert_eq!(moved.removed, 16);
        assert_eq!(cache.meshes().count(), 0);
    }

    #[test]
    fn chunk_surfaces_preserve_material_map_bindings() {
        let mut field = HeightField::flat(17, 17, 1., 0.).unwrap();
        field
            .set_normal_layer(
                0,
                Some(Texture::new(1, 1, vec![128, 128, 255, 255]).unwrap()),
            )
            .unwrap();
        field
            .set_roughness_layer(0, Some(Texture::new(1, 1, vec![70, 0, 0, 255]).unwrap()))
            .unwrap();
        let full = field.to_mesh().unwrap();
        let surface = TerrainSurface::new(&field).unwrap();
        let grid = TerrainChunkGrid::new(&field, 8).unwrap();
        let chunk = grid.build(&field, [1, 0], 0).unwrap();
        let mesh = chunk.render_mesh(&surface).unwrap();
        assert_eq!(mesh.normal_textures(), full.normal_textures());
        assert_eq!(
            mesh.metallic_roughness_textures(),
            full.metallic_roughness_textures()
        );
        assert_eq!(mesh.texcoords(), chunk.uv);
        let n = mesh.normal_textures()[0].unwrap().texture as usize;
        assert_eq!(
            mesh.textures()[n].pixels().as_ptr(),
            surface.textures[n].pixels().as_ptr()
        );
    }

    #[test]
    fn chunk_surfaces_share_pixels_and_keep_full_field_uvs() {
        let mut field = HeightField::flat(33, 33, 1., 0.).unwrap();
        field.paint([0., 0.], 5., 1., 1).unwrap();
        for layered in [false, true] {
            if layered {
                field
                    .set_layer_texture(1, Some(Texture::new(1, 1, vec![20, 80, 30, 255]).unwrap()))
                    .unwrap();
            }
            let full = field.to_mesh().unwrap();
            let surface = TerrainSurface::new(&field).unwrap();
            let grid = TerrainChunkGrid::new(&field, 16).unwrap();
            let chunk = grid.build(&field, [1, 0], 0).unwrap();
            let mesh = chunk.render_mesh(&surface).unwrap();
            assert_eq!(mesh.texcoords(), chunk.uv);
            assert_eq!(mesh.materials(), full.materials());
            assert_eq!(mesh.textures()[0].pixels(), full.textures()[0].pixels());
            assert_eq!(
                mesh.textures()[0].pixels().as_ptr(),
                surface.textures[0].pixels().as_ptr()
            );
            for (position, uv) in chunk.vertices.iter().zip(&chunk.uv) {
                let x = (position[0] + 16.) as usize;
                let z = (position[2] + 16.) as usize;
                assert_eq!(*uv, full.texcoords()[z * 33 + x]);
            }
        }
    }

    #[test]
    fn terrain_cache_reuses_tiles_and_rebuilds_only_dirty_neighbors() {
        let field = HeightField::new(65, 65, 1., vec![0.; 65 * 65]).unwrap();
        let mut cache = TerrainChunkCache::new(&field, 16).unwrap();
        let first = cache.update(&field, [0.; 3], 100., None).unwrap();
        assert_eq!(first.built, 16);
        let same = cache.update(&field, [0.; 3], 100., None).unwrap();
        assert_eq!(same.retained, 16);
        assert_eq!(same.built, 0);
        let mut edited = field.clone();
        edited
            .sculpt(
                [0., 0.],
                crate::Brush {
                    mode: crate::BrushMode::Raise,
                    radius: 0.5,
                    strength: 1.,
                },
            )
            .unwrap();
        let changed = cache
            .update(&edited, [0.; 3], 100., Some([[32, 32], [32, 32]]))
            .unwrap();
        assert_eq!(changed.built, 4);
        assert_eq!(changed.retained, 12);
        let moved = cache
            .update(&edited, [1000., 0., 1000.], 10., None)
            .unwrap();
        assert_eq!(moved.removed, 16);
        assert_eq!(cache.chunks().count(), 0);
        let other = HeightField::new(65, 65, 2., vec![0.; 65 * 65]).unwrap();
        assert!(cache.update(&other, [0.; 3], 10., None).is_err());
    }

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
