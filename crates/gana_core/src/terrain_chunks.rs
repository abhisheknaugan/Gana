//! CPU-side terrain tiles for a future streaming renderer.
use super::{
    layers, maps, HeightField, TerrainEdgeNormalSet, TerrainEdgeNormals, TERRAIN_LAYER_COLORS,
};
use crate::{Material, Mesh, MeshAsset, NormalTexture, Texture};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[path = "terrain_surface_bake.rs"]
mod surface_bake;
pub use surface_bake::TerrainSurfaceBake;
#[path = "terrain_border_diff.rs"]
mod border_diff;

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
    source: SurfaceSource,
    pub(super) materials: Vec<Material>,
    pub(super) textures: Vec<Texture>,
    pub(super) material_textures: Vec<Option<u32>>,
    pub(super) normal_textures: Vec<Option<NormalTexture>>,
    pub(super) metallic_roughness_textures: Vec<Option<u32>>,
}

struct SurfaceSource {
    dimensions: (usize, usize),
    paint: Option<Arc<[[u8; 4]]>>,
    layers: [Option<Arc<Texture>>; 4],
    normal_layers: [Option<Arc<Texture>>; 4],
    roughness_layers: [Option<Arc<Texture>>; 4],
    layer_tiles: u8,
}

/// In-process identity of immutable surface inputs. Keep the source field or a
/// matching surface alive while using this key in a cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerrainSurfaceKey {
    dimensions: (usize, usize),
    paint: Option<usize>,
    layers: [Option<usize>; 4],
    normal_layers: [Option<usize>; 4],
    roughness_layers: [Option<usize>; 4],
    layer_tiles: u8,
}

impl TerrainSurfaceKey {
    pub fn of(field: &HeightField) -> Self {
        fn pointers<T: ?Sized>(values: &[Option<Arc<T>>; 4]) -> [Option<usize>; 4] {
            std::array::from_fn(|i| {
                values[i]
                    .as_ref()
                    .map(|v| Arc::as_ptr(v) as *const () as usize)
            })
        }
        Self {
            dimensions: (field.width, field.depth),
            paint: field
                .paint
                .as_ref()
                .map(|v| Arc::as_ptr(v) as *const () as usize),
            layers: pointers(&field.layers),
            normal_layers: pointers(&field.normal_layers),
            roughness_layers: pointers(&field.roughness_layers),
            layer_tiles: field.layer_tiles,
        }
    }
}

enum SurfaceUpdate {
    Unchanged,
    Bake,
    Shared(Arc<TerrainSurface>),
}

impl From<bool> for SurfaceUpdate {
    fn from(changed: bool) -> Self {
        if changed {
            Self::Bake
        } else {
            Self::Unchanged
        }
    }
}

/// Retains renderable CPU meshes for nearby terrain chunks.
pub struct TerrainRenderCache {
    chunks: TerrainChunkCache,
    surface: Arc<TerrainSurface>,
    meshes: BTreeMap<[usize; 2], (u32, MeshAsset)>,
}

impl TerrainRenderCache {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        let chunks = TerrainChunkCache::new(field, cells)?;
        let surface = Arc::new(TerrainSurface::new(field)?);
        Ok(Self {
            chunks,
            surface,
            meshes: BTreeMap::new(),
        })
    }

    /// Reuse a baked surface for a field with the same surface inputs.
    pub fn with_surface(
        field: &HeightField,
        cells: usize,
        surface: Arc<TerrainSurface>,
    ) -> Result<Self, String> {
        if !surface.matches_field(field) {
            return Err("Terrain surface does not match field".into());
        }
        Ok(Self {
            chunks: TerrainChunkCache::new(field, cells)?,
            surface,
            meshes: BTreeMap::new(),
        })
    }

    pub fn shared_surface(&self) -> Arc<TerrainSurface> {
        Arc::clone(&self.surface)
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

    /// Replace shared-border normals and queue resident chunks for rebuilding.
    pub fn set_edge_normals(&mut self, normals: TerrainEdgeNormals) -> Result<bool, String> {
        self.chunks.set_edge_normals(normals)
    }

    /// Install validated shared normals without copying their samples.
    pub fn set_shared_edge_normals(
        &mut self,
        normals: TerrainEdgeNormalSet,
    ) -> Result<bool, String> {
        self.chunks.set_shared_edge_normals(normals)
    }

    /// Advance border comparison without replacing active normals until complete.
    pub fn set_shared_edge_normals_budgeted(
        &mut self,
        normals: TerrainEdgeNormalSet,
        budget: usize,
    ) -> Result<(bool, usize), String> {
        self.chunks
            .set_shared_edge_normals_budgeted(normals, budget)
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
        self.update_with_view(
            field,
            (camera, radius),
            dirty,
            surface_changed.into(),
            None,
            (None, None),
        )
    }

    pub fn update_screen(
        &mut self,
        field: &HeightField,
        camera: [f32; 3],
        radius: f32,
        dirty: Option<[[usize; 2]; 2]>,
        surface_changed: bool,
        view: TerrainLodView,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (camera, radius),
            dirty,
            surface_changed.into(),
            Some(view),
            (None, None),
        )
    }

    pub fn update_screen_budgeted(
        &mut self,
        field: &HeightField,
        dirty: Option<[[usize; 2]; 2]>,
        surface_changed: bool,
        view: TerrainStreamView,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (view.camera, view.radius),
            dirty,
            surface_changed.into(),
            Some(view.lod),
            (Some(view.max_new_chunks), None),
        )
    }

    /// Bound geometry and render-mesh rebuilds, retaining old meshes until
    /// deferred edits or LOD changes are processed.
    pub fn update_screen_work_budgeted(
        &mut self,
        field: &HeightField,
        dirty: Option<[[usize; 2]; 2]>,
        surface_changed: bool,
        view: TerrainStreamView,
        max_builds: usize,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (view.camera, view.radius),
            dirty,
            surface_changed.into(),
            Some(view.lod),
            (Some(view.max_new_chunks), Some(max_builds)),
        )
    }

    /// Update with an optional already baked surface. A supplied surface marks
    /// all resident chunks dirty, just like a surface edit.
    pub fn update_screen_work_budgeted_with_surface(
        &mut self,
        field: &HeightField,
        dirty: Option<[[usize; 2]; 2]>,
        surface: Option<Arc<TerrainSurface>>,
        view: TerrainStreamView,
        max_builds: usize,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (view.camera, view.radius),
            dirty,
            surface.map_or(SurfaceUpdate::Unchanged, SurfaceUpdate::Shared),
            Some(view.lod),
            (Some(view.max_new_chunks), Some(max_builds)),
        )
    }

    fn update_with_view(
        &mut self,
        field: &HeightField,
        (camera, radius): ([f32; 3], f32),
        dirty: Option<[[usize; 2]; 2]>,
        surface_update: SurfaceUpdate,
        view: Option<TerrainLodView>,
        (max_new_chunks, max_builds): (Option<usize>, Option<usize>),
    ) -> Result<TerrainChunkUpdate, String> {
        let dirty = if !matches!(surface_update, SurfaceUpdate::Unchanged) {
            let (width, depth, _) = field.dimensions();
            Some([[0, 0], [width - 1, depth - 1]])
        } else {
            dirty
        };
        let next_surface = match surface_update {
            SurfaceUpdate::Unchanged => None,
            SurfaceUpdate::Bake => Some(Arc::new(TerrainSurface::new(field)?)),
            SurfaceUpdate::Shared(surface) => {
                if !surface.matches_field(field) {
                    return Err("Terrain surface does not match field".into());
                }
                Some(surface)
            }
        };
        match (view, max_new_chunks, max_builds) {
            (Some(view), Some(limit), Some(builds)) => self.chunks.update_work_budgeted(
                field,
                dirty,
                TerrainStreamView {
                    camera,
                    radius,
                    lod: view,
                    max_new_chunks: limit,
                },
                builds,
            )?,
            (Some(view), Some(limit), _) => self.chunks.update_screen_budgeted(
                field,
                dirty,
                TerrainStreamView {
                    camera,
                    radius,
                    lod: view,
                    max_new_chunks: limit,
                },
            )?,
            (Some(view), None, _) => self
                .chunks
                .update_screen(field, camera, radius, dirty, view)?,
            (None, _, _) => self.chunks.update(field, camera, radius, dirty)?,
        };
        let surface = next_surface.as_ref().unwrap_or(&self.surface);
        let mut rebuilt = Vec::new();
        for chunk in self.chunks.chunks() {
            if self.chunks.last_built.contains(&chunk.coordinate)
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
    /// Check immutable surface inputs without comparing height samples or pixels.
    pub fn matches_field(&self, field: &HeightField) -> bool {
        fn same<T: ?Sized>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        let source = &self.source;
        source.dimensions == (field.width, field.depth)
            && source.layer_tiles == field.layer_tiles
            && same(&source.paint, &field.paint)
            && source
                .layers
                .iter()
                .zip(&field.layers)
                .all(|(a, b)| same(a, b))
            && source
                .normal_layers
                .iter()
                .zip(&field.normal_layers)
                .all(|(a, b)| same(a, b))
            && source
                .roughness_layers
                .iter()
                .zip(&field.roughness_layers)
                .all(|(a, b)| same(a, b))
    }

    pub fn new(field: &HeightField) -> Result<Self, String> {
        let mut bake = TerrainSurfaceBake::new(field);
        bake.step(usize::MAX)?;
        bake.finish()
    }

    fn from_bakes(
        field: &HeightField,
        color: Option<Texture>,
        mut normal_map: Option<Texture>,
        mut roughness_map: Option<Texture>,
        weights: Option<Texture>,
    ) -> Result<Self, String> {
        let (width, depth, _) = field.dimensions();
        let mut result = Self {
            source: SurfaceSource {
                dimensions: (width, depth),
                paint: field.paint.clone(),
                layers: field.layers.clone(),
                normal_layers: field.normal_layers.clone(),
                roughness_layers: field.roughness_layers.clone(),
                layer_tiles: field.layer_tiles,
            },
            materials: Vec::new(),
            textures: Vec::new(),
            material_textures: Vec::new(),
            normal_textures: Vec::new(),
            metallic_roughness_textures: Vec::new(),
        };
        if field.has_layer_maps() {
            result
                .textures
                .push(color.ok_or("Missing terrain color bake")?);
            result
                .textures
                .push(weights.ok_or("Missing terrain weight bake")?);
            let flags = field
                .layers
                .iter()
                .flat_map(|t| [u8::from(t.is_some()), field.layer_tiles, 0, 255])
                .collect();
            result.textures.push(Texture::new(4, 1, flags)?);
            result
                .textures
                .extend(field.layers.iter().flatten().map(|t| (**t).clone()));
            let mut normal = None;
            let mut roughness = None;
            for (maps, is_normal) in [
                (&field.normal_layers, true),
                (&field.roughness_layers, false),
            ] {
                if !maps.iter().any(Option::is_some) {
                    continue;
                }
                let index = result.textures.len() as u32;
                result.textures.push(if is_normal {
                    normal_map.take().ok_or("Missing terrain normal bake")?
                } else {
                    roughness_map
                        .take()
                        .ok_or("Missing terrain roughness bake")?
                });
                if is_normal {
                    normal = Some(NormalTexture {
                        texture: index,
                        scale: 1.,
                    });
                } else {
                    roughness = Some(index);
                }
                let flags = maps
                    .iter()
                    .flat_map(|t| {
                        [
                            u8::from(t.is_some()),
                            field.layer_tiles,
                            u8::from(is_normal),
                            255,
                        ]
                    })
                    .collect();
                result.textures.push(Texture::new(4, 1, flags)?);
                result
                    .textures
                    .extend(maps.iter().flatten().map(|t| (**t).clone()));
            }
            result.materials.push(Material {
                base_color: [1.; 4],
                roughness: if roughness.is_some() {
                    1.
                } else {
                    Material::default().roughness
                },
                ..Material::default()
            });
            result.material_textures.push(Some(0));
            if normal.is_some() {
                result.normal_textures.push(normal);
            }
            if roughness.is_some() {
                result.metallic_roughness_textures.push(roughness);
            }
        } else if field.paint_weights().is_some() {
            result.materials.push(Material {
                base_color: [1.; 4],
                ..Material::default()
            });
            result.material_textures.push(Some(0));
            result
                .textures
                .push(color.ok_or("Missing terrain color bake")?);
            result
                .textures
                .push(weights.ok_or("Missing terrain weight bake")?);
        }
        Ok(result)
    }
}

/// Keeps nearby CPU tiles alive between camera updates.
pub struct TerrainChunkCache {
    grid: TerrainChunkGrid,
    chunks: HashMap<[usize; 2], TerrainChunk>,
    errors: HashMap<[usize; 2], TerrainLodError>,
    edge_normals: TerrainEdgeNormalSet,
    border_diff: Option<border_diff::BorderDiff>,
    pending_dirty: HashSet<[usize; 2]>,
    last_built: HashSet<[usize; 2]>,
}

/// Projection settings for terrain screen-error selection.
#[derive(Clone, Copy, Debug)]
pub struct TerrainLodView {
    pub vertical_fov: f32,
    pub viewport_height: u32,
    pub max_pixels: f32,
}

/// Camera, projection and new-chunk budget for a terrain update.
#[derive(Clone, Copy, Debug)]
pub struct TerrainStreamView {
    pub camera: [f32; 3],
    pub radius: f32,
    pub lod: TerrainLodView,
    pub max_new_chunks: usize,
}

struct TerrainLodError {
    errors: Vec<f32>,
    height_range: [f32; 2],
}

/// Merge sorted border maps to find additions, removals and changed samples.
fn changed_border_samples<'a>(
    old: &'a TerrainEdgeNormals,
    new: &'a TerrainEdgeNormals,
) -> impl Iterator<Item = [usize; 2]> + 'a {
    use std::cmp::Ordering;
    let mut old = old.iter().peekable();
    let mut new = new.iter().peekable();
    std::iter::from_fn(move || loop {
        match (old.peek(), new.peek()) {
            (Some((a, _)), Some((b, _))) => match a.cmp(b) {
                Ordering::Less => return old.next().map(|(point, _)| *point),
                Ordering::Greater => return new.next().map(|(point, _)| *point),
                Ordering::Equal => {
                    let (point, before) = old.next().unwrap();
                    let (_, after) = new.next().unwrap();
                    if before != after {
                        return Some(*point);
                    }
                }
            },
            (Some(_), None) => return old.next().map(|(point, _)| *point),
            (None, Some(_)) => return new.next().map(|(point, _)| *point),
            (None, None) => return None,
        }
    })
}

impl TerrainChunkCache {
    pub fn new(field: &HeightField, cells: usize) -> Result<Self, String> {
        Ok(Self {
            grid: TerrainChunkGrid::new(field, cells)?,
            chunks: HashMap::new(),
            errors: HashMap::new(),
            edge_normals: {
                let (width, depth, _) = field.dimensions();
                TerrainEdgeNormalSet::new(width, depth, TerrainEdgeNormals::new())?
            },
            border_diff: None,
            pending_dirty: HashSet::new(),
            last_built: HashSet::new(),
        })
    }

    /// Override border normals. Keep old geometry until each chunk is rebuilt.
    pub fn set_edge_normals(&mut self, normals: TerrainEdgeNormals) -> Result<bool, String> {
        let (width, depth) = (self.grid.width, self.grid.depth);
        self.set_shared_edge_normals(TerrainEdgeNormalSet::new(width, depth, normals)?)
    }

    /// Install a validated set. Existing geometry remains available until rebuilt.
    pub fn set_shared_edge_normals(
        &mut self,
        normals: TerrainEdgeNormalSet,
    ) -> Result<bool, String> {
        self.border_diff = None;
        if normals.dimensions() != [self.grid.width, self.grid.depth] {
            return Err("Terrain border dimensions do not match".into());
        }
        if self.edge_normals.shares_storage(&normals) {
            return Ok(false);
        }
        // A changed sample can belong to the chunks on either side of a grid
        // boundary. Interior chunks cannot use border overrides.
        let changed = changed_border_samples(&self.edge_normals, &normals);
        let cells = self.grid.cells;
        let mut any_changed = false;
        for [x, z] in changed {
            any_changed = true;
            for cx in [x / cells, x.saturating_sub(1) / cells] {
                for cz in [z / cells, z.saturating_sub(1) / cells] {
                    let coord = [cx, cz];
                    if self.chunks.contains_key(&coord) {
                        self.pending_dirty.insert(coord);
                    }
                }
            }
        }
        self.edge_normals = normals;
        if !any_changed {
            return Ok(false);
        }
        self.last_built.clear();
        Ok(true)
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
        self.update_with_view(field, (camera, radius), dirty, None, (None, None))
    }

    /// Select LOD from cached height errors and a conservative distance to the
    /// chunk bounds. Dirty sample bounds invalidate both geometry and errors.
    pub fn update_screen(
        &mut self,
        field: &HeightField,
        camera: [f32; 3],
        radius: f32,
        dirty: Option<[[usize; 2]; 2]>,
        view: TerrainLodView,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(field, (camera, radius), dirty, Some(view), (None, None))
    }

    /// Limit newly loaded chunks per update, nearest first. Existing dirty
    /// chunks and LOD changes are rebuilt immediately to keep edits coherent.
    /// A zero limit updates existing chunks without loading new ones.
    pub fn update_screen_budgeted(
        &mut self,
        field: &HeightField,
        dirty: Option<[[usize; 2]; 2]>,
        view: TerrainStreamView,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (view.camera, view.radius),
            dirty,
            Some(view.lod),
            (Some(view.max_new_chunks), None),
        )
    }

    /// Bound all geometry builds, including dirty chunks and LOD changes.
    /// Deferred resident chunks keep their previous geometry until rebuilt.
    pub fn update_work_budgeted(
        &mut self,
        field: &HeightField,
        dirty: Option<[[usize; 2]; 2]>,
        view: TerrainStreamView,
        max_builds: usize,
    ) -> Result<TerrainChunkUpdate, String> {
        self.update_with_view(
            field,
            (view.camera, view.radius),
            dirty,
            Some(view.lod),
            (Some(view.max_new_chunks), Some(max_builds)),
        )
    }

    fn update_with_view(
        &mut self,
        field: &HeightField,
        (camera, radius): ([f32; 3], f32),
        dirty: Option<[[usize; 2]; 2]>,
        view: Option<TerrainLodView>,
        (max_new_chunks, max_builds): (Option<usize>, Option<usize>),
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
        self.pending_dirty.extend(
            dirty
                .iter()
                .filter(|coord| self.chunks.contains_key(*coord))
                .copied(),
        );
        // Error estimates must reflect edits even while geometry is deferred.
        self.errors.retain(|coord, _| !dirty.contains(coord));
        if let Some(view) = view {
            self.grid.screen_lod(
                &vec![0.; self.grid.max_lod() as usize + 1],
                1.,
                view.vertical_fov,
                view.viewport_height,
                view.max_pixels,
                0,
            )?;
        }
        let mut keep = HashSet::new();
        let mut rebuilt = Vec::new();
        let mut new_errors = HashMap::new();
        // Include the retention band so previously resident chunks can survive
        // outside the load radius without scanning the entire heightfield.
        let mut nearby: Vec<_> = self
            .grid
            .coordinates_near(camera, radius * 1.1)
            .map(|coord| {
                let [a, b] = self.grid.range(coord).unwrap();
                let mut distance_sq = 0.;
                for (axis, size) in [(0, width), (1, depth)] {
                    let min = (a[axis] as f32 - (size - 1) as f32 * 0.5) * spacing;
                    let max = (b[axis] as f32 - (size - 1) as f32 * 0.5) * spacing;
                    let value = camera[axis * 2];
                    distance_sq += (value - value.clamp(min, max)).powi(2);
                }
                (coord, distance_sq.sqrt())
            })
            .collect();
        if max_new_chunks.is_some() {
            nearby.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        }
        let mut loaded = 0;
        for (coord, distance) in nearby {
            let previous = self.chunks.get(&coord);
            let limit = if previous.is_some() {
                radius * 1.1
            } else {
                radius
            };
            if distance > limit {
                continue;
            }
            if previous.is_none() {
                if max_new_chunks.is_some_and(|limit| loaded >= limit)
                    || max_builds.is_some_and(|limit| rebuilt.len() >= limit)
                {
                    continue;
                }
                loaded += 1;
            }
            keep.insert(coord);
            // A dirty resident chunk may also need an expensive error scan.
            // Keep its previous geometry and postpone that scan with the build.
            if self.pending_dirty.contains(&coord)
                && max_builds.is_some_and(|limit| rebuilt.len() >= limit)
            {
                continue;
            }
            let previous_lod = previous.map_or(0, |c| c.lod);
            let lod = if let Some(view) = view {
                let error = self.errors.get(&coord);
                let error = match error {
                    Some(error) => error,
                    None => {
                        let [a, b] = self.grid.range(coord).unwrap();
                        let mut height_range = [f32::INFINITY, f32::NEG_INFINITY];
                        for z in a[1]..=b[1] {
                            for x in a[0]..=b[0] {
                                let h = field.heights()[z * width + x];
                                height_range[0] = height_range[0].min(h);
                                height_range[1] = height_range[1].max(h);
                            }
                        }
                        new_errors.entry(coord).or_insert(TerrainLodError {
                            errors: self.grid.lod_errors(field, coord)?,
                            height_range,
                        })
                    }
                };
                let dy = camera[1] - camera[1].clamp(error.height_range[0], error.height_range[1]);
                self.grid.screen_lod(
                    &error.errors,
                    distance.hypot(dy),
                    view.vertical_fov,
                    view.viewport_height,
                    view.max_pixels,
                    previous_lod,
                )?
            } else {
                self.grid.distance_lod(distance, spacing, previous_lod)
            };
            if previous.is_none_or(|c| c.lod != lod) || self.pending_dirty.contains(&coord) {
                if max_builds.is_some_and(|limit| rebuilt.len() >= limit) {
                    continue;
                }
                rebuilt.push((
                    coord,
                    self.grid
                        .build_with_edge_normals(field, coord, lod, &self.edge_normals)?,
                ));
            }
        }
        let old_count = self.chunks.len();
        self.chunks.retain(|coord, _| keep.contains(coord));
        self.errors.retain(|coord, _| keep.contains(coord));
        self.errors.extend(new_errors);
        let removed = old_count - self.chunks.len();
        let built = rebuilt.len();
        self.last_built = rebuilt.iter().map(|(coord, _)| *coord).collect();
        self.pending_dirty
            .retain(|coord| keep.contains(coord) && !self.last_built.contains(coord));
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

    /// Enumerate only tiles whose horizontal bounds can intersect the view.
    fn coordinates_near(&self, camera: [f32; 3], radius: f32) -> impl Iterator<Item = [usize; 2]> {
        let [nx, nz] = self.dimensions();
        let axis = |position: f32, samples: usize, count: usize| {
            let half = (samples - 1) as f64 * 0.5;
            let step = self.cells as f64;
            let center = f64::from(position) / f64::from(self.spacing) + half;
            let radius = f64::from(radius) / f64::from(self.spacing);
            // Include the tile on both sides of an exact grid boundary.
            let lo =
                (((center - radius) / step).ceil() - 1.).clamp(0., (count - 1) as f64) as usize;
            let hi = ((center + radius) / step)
                .floor()
                .clamp(0., (count - 1) as f64) as usize;
            lo..=hi
        };
        let xs = axis(camera[0], self.width, nx);
        let zs = axis(camera[2], self.depth, nz);
        zs.flat_map(move |z| xs.clone().map(move |x| [x, z]))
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
        self.build_with_edge_normals(field, coordinate, lod, &TerrainEdgeNormals::new())
    }

    fn build_with_edge_normals(
        &self,
        field: &HeightField,
        coordinate: [usize; 2],
        lod: u32,
        edge_normals: &TerrainEdgeNormals,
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
        let push_vertex = |chunk: &mut TerrainChunk, x: usize, z: usize| {
            let index = chunk.vertices.len() as u32;
            chunk.vertices.push(field.grid_position(x, z));
            let (lx, rx) = (x.saturating_sub(1), (x + 1).min(width - 1));
            let (bz, fz) = (z.saturating_sub(1), (z + 1).min(depth - 1));
            let h = field.heights();
            let dx = (h[z * width + rx] - h[z * width + lx]) / ((rx - lx) as f32 * spacing);
            let dz = (h[fz * width + x] - h[bz * width + x]) / ((fz - bz) as f32 * spacing);
            let length = (dx * dx + 1. + dz * dz).sqrt();
            chunk
                .normals
                .push(edge_normals.get(&[x, z]).copied().unwrap_or([
                    -dx / length,
                    1. / length,
                    -dz / length,
                ]));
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
            index
        };
        for &z in &zs {
            for &x in &xs {
                push_vertex(&mut chunk, x, z);
            }
        }
        let (nx, nz) = (xs.len(), zs.len());
        for z in 0..nz - 1 {
            for x in 0..nx - 1 {
                let a = (z * nx + x) as u32;
                let c = a + nx as u32;
                let (x0, x1, z0, z1) = (xs[x], xs[x + 1], zs[z], zs[z + 1]);
                let left = x == 0;
                let right = x + 2 == nx;
                let top = z == 0;
                let bottom = z + 2 == nz;
                if (x1 - x0 == 1 && z1 - z0 == 1) || !(left || right || top || bottom) {
                    chunk.triangles.extend([[a, c, a + 1], [a + 1, c, c + 1]]);
                    continue;
                }
                // Every chunk uses the original heightfield samples on its perimeter.
                // Adjacent LODs then share identical edges without overlapping skirts.
                let mut ring = Vec::new();
                ring.push(a);
                if left {
                    for zz in z0 + 1..z1 {
                        ring.push(push_vertex(&mut chunk, x0, zz));
                    }
                }
                ring.push(c);
                if bottom {
                    for xx in x0 + 1..x1 {
                        ring.push(push_vertex(&mut chunk, xx, z1));
                    }
                }
                ring.push(c + 1);
                if right {
                    for zz in (z0 + 1..z1).rev() {
                        ring.push(push_vertex(&mut chunk, x1, zz));
                    }
                }
                ring.push(a + 1);
                if top {
                    for xx in (x0 + 1..x1).rev() {
                        ring.push(push_vertex(&mut chunk, xx, z0));
                    }
                }
                let corners = [a, c, c + 1, a + 1].map(|i| i as usize);
                let center = chunk.vertices.len() as u32;
                let position = std::array::from_fn(|axis| {
                    corners
                        .iter()
                        .map(|&i| chunk.vertices[i][axis])
                        .sum::<f32>()
                        * 0.25
                });
                let normal: [f32; 3] = std::array::from_fn(|axis| {
                    corners.iter().map(|&i| chunk.normals[i][axis]).sum::<f32>()
                });
                let norm = normal.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.0001);
                let uv = std::array::from_fn(|axis| {
                    corners.iter().map(|&i| chunk.uv[i][axis]).sum::<f32>() * 0.25
                });
                chunk.vertices.push(position);
                chunk.normals.push(normal.map(|v| v / norm));
                chunk.uv.push(uv);
                for i in 0..ring.len() {
                    chunk
                        .triangles
                        .push([center, ring[i], ring[(i + 1) % ring.len()]]);
                }
            }
        }
        Ok(chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_border_normals_validate_once_and_match_cache_dimensions() {
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let mut cache = TerrainRenderCache::new(&field, 8).unwrap();
        let mut normals = TerrainEdgeNormals::new();
        normals.insert([0, 0], [1., 0., 0.]);
        let shared = TerrainEdgeNormalSet::new(9, 9, normals.clone()).unwrap();
        assert!(shared.shares_storage(&shared.clone()));
        assert!(cache.set_shared_edge_normals(shared.clone()).unwrap());
        assert!(cache.chunks.edge_normals.shares_storage(&shared));
        assert!(!cache.set_shared_edge_normals(shared).unwrap());
        let equal = TerrainEdgeNormalSet::new(9, 9, normals.clone()).unwrap();
        assert!(!cache.set_shared_edge_normals(equal.clone()).unwrap());
        assert!(cache.chunks.edge_normals.shares_storage(&equal));
        assert!(cache.chunks.pending_dirty.is_empty());
        let wrong_size = TerrainEdgeNormalSet::new(5, 5, normals.clone()).unwrap();
        assert!(cache.set_shared_edge_normals(wrong_size).is_err());
        normals.insert([4, 4], [0., 1., 0.]);
        assert!(TerrainEdgeNormalSet::new(9, 9, normals).is_err());
        let invalid = [([0, 0], [f32::NAN, 0., 0.])].into_iter().collect();
        assert!(TerrainEdgeNormalSet::new(9, 9, invalid).is_err());
        assert!(TerrainEdgeNormalSet::new(0, 0, TerrainEdgeNormals::new()).is_err());
    }

    #[test]
    fn border_normals_invalidate_rendered_chunks() {
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let mut cache = TerrainRenderCache::new(&field, 8).unwrap();
        cache.update(&field, [0.; 3], 100., None, false).unwrap();
        let mut normals = TerrainEdgeNormals::new();
        normals.insert([0, 0], [1., 0., 0.]);
        assert!(cache.set_edge_normals(normals.clone()).unwrap());
        assert_eq!(cache.assets().count(), 1);
        assert!(!cache.set_edge_normals(normals.clone()).unwrap());
        cache.update(&field, [0.; 3], 100., None, false).unwrap();
        let chunk = cache.chunks.chunks().next().unwrap();
        assert_eq!(chunk.normals[0], [1., 0., 0.]);
        assert_eq!(chunk.normals.len(), 81);
        normals.insert([4, 4], [0., 1., 0.]);
        assert!(cache.set_edge_normals(normals).is_err());
        assert_eq!(cache.assets().count(), 1);
    }

    #[test]
    fn mixed_lod_edges_share_exact_height_samples_and_normals() {
        let mut heights = vec![0.; 17 * 9];
        heights[4 * 17 + 8] = -100.;
        let field = HeightField::new(17, 9, 1., heights).unwrap();
        let grid = TerrainChunkGrid::new(&field, 8).unwrap();
        for lod in 0..=grid.max_lod() {
            let left = grid.build(&field, [0, 0], lod).unwrap();
            let right = grid.build(&field, [1, 0], 0).unwrap();
            for z in 0..9 {
                let position = field.grid_position(8, z);
                let find =
                    |chunk: &TerrainChunk| chunk.vertices.iter().position(|p| *p == position);
                let a = find(&left).expect("coarse edge sample");
                let b = find(&right).expect("fine edge sample");
                assert_eq!(left.normals[a], right.normals[b]);
                assert_eq!(left.uv[a], right.uv[b]);
            }
            assert!(left.vertices.iter().all(|p| p[1] >= -100.));
            assert!(left
                .triangles
                .iter()
                .all(|t| t.iter().all(|&i| (i as usize) < left.vertices.len())));
        }
    }

    #[test]
    fn partial_chunks_keep_matching_boundary_segments_and_upward_winding() {
        let heights = (0..14 * 19)
            .map(|i| ((i * 17 % 31) as f32 - 15.) * 0.3)
            .collect();
        let field = HeightField::new(19, 14, 1., heights).unwrap();
        let grid = TerrainChunkGrid::new(&field, 8).unwrap();
        let segments = |chunk: &TerrainChunk, axis: usize, fixed: f32| {
            let mut edges = std::collections::BTreeSet::new();
            for t in &chunk.triangles {
                let p = t.map(|i| chunk.vertices[i as usize]);
                let winding = (p[1][2] - p[0][2]) * (p[2][0] - p[0][0])
                    - (p[1][0] - p[0][0]) * (p[2][2] - p[0][2]);
                assert!(winding > 0.);
                for i in 0..3 {
                    let (a, b) = (p[i], p[(i + 1) % 3]);
                    if a[axis] == fixed && b[axis] == fixed {
                        let other = 2 - axis;
                        let pair = if a[other] < b[other] {
                            [a[other].to_bits(), b[other].to_bits()]
                        } else {
                            [b[other].to_bits(), a[other].to_bits()]
                        };
                        edges.insert(pair);
                    }
                }
            }
            edges
        };
        for lod in 0..=grid.max_lod() {
            let a = grid.build(&field, [1, 1], lod).unwrap();
            let b = grid.build(&field, [2, 1], 0).unwrap();
            let c = grid.build(&field, [1, 0], 0).unwrap();
            let x = field.grid_position(16, 8)[0];
            let z = field.grid_position(8, 8)[2];
            assert_eq!(segments(&a, 0, x), segments(&b, 0, x));
            assert_eq!(segments(&a, 2, z), segments(&c, 2, z));
            assert!(!segments(&a, 0, x).is_empty());
        }
    }

    #[test]
    #[ignore = "synthetic terrain boundary build benchmark"]
    fn benchmark_stitched_terrain_chunks() {
        use std::hint::black_box;
        use std::time::Instant;
        let heights = (0..257 * 257)
            .map(|i| ((i * 17 % 31) as f32 - 15.) * 0.1)
            .collect();
        let field = HeightField::new(257, 257, 1., heights).unwrap();
        let grid = TerrainChunkGrid::new(&field, 16).unwrap();
        for lod in 0..=grid.max_lod() {
            let start = Instant::now();
            let mut vertices = 0;
            for _ in 0..4 {
                for z in 0..16 {
                    for x in 0..16 {
                        let chunk = grid.build(&field, [x, z], lod).unwrap();
                        vertices += chunk.vertices.len();
                        black_box(chunk);
                    }
                }
            }
            println!(
                "stitched terrain LOD {lod}: {:?}, {vertices} vertices",
                start.elapsed()
            );
        }
    }

    #[test]
    fn shared_terrain_storage_detects_copy_on_write_edits() {
        let field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let mut copy = field.clone();
        assert!(field.shares_storage(&copy));
        copy.sculpt(
            [0., 0.],
            crate::Brush {
                mode: crate::BrushMode::Raise,
                radius: 2.,
                strength: 1.,
            },
        )
        .unwrap();
        assert!(!field.shares_storage(&copy));
    }

    #[test]
    fn budgeted_render_cache_loads_nearest_tiles_and_converges() {
        let field = HeightField::flat(65, 65, 1., 0.).unwrap();
        let view = TerrainLodView {
            vertical_fov: 1.,
            viewport_height: 1080,
            max_pixels: 2.,
        };
        let mut cache = TerrainRenderCache::new(&field, 16).unwrap();
        assert_eq!(
            cache
                .update_screen_budgeted(
                    &field,
                    None,
                    false,
                    TerrainStreamView {
                        camera: [0.; 3],
                        radius: 100.,
                        lod: view,
                        max_new_chunks: 0
                    }
                )
                .unwrap()
                .built,
            0
        );
        let first = cache
            .update_screen_budgeted(
                &field,
                None,
                false,
                TerrainStreamView {
                    camera: [0.; 3],
                    radius: 100.,
                    lod: view,
                    max_new_chunks: 1,
                },
            )
            .unwrap();
        assert_eq!(first.built, 1);
        let coord = cache.assets().next().unwrap().0;
        assert!([[1, 1], [1, 2], [2, 1], [2, 2]].contains(&coord));
        for _ in 0..15 {
            assert!(
                cache
                    .update_screen_budgeted(
                        &field,
                        None,
                        false,
                        TerrainStreamView {
                            camera: [0.; 3],
                            radius: 100.,
                            lod: view,
                            max_new_chunks: 1
                        }
                    )
                    .unwrap()
                    .built
                    <= 1
            );
        }
        assert_eq!(cache.assets().count(), 16);
        assert_eq!(
            cache
                .update_screen_budgeted(
                    &field,
                    None,
                    false,
                    TerrainStreamView {
                        camera: [0.; 3],
                        radius: 100.,
                        lod: view,
                        max_new_chunks: 1
                    }
                )
                .unwrap()
                .built,
            0
        );
    }

    #[test]
    fn work_budget_defers_dirty_geometry_and_surface_until_converged() {
        let flat = HeightField::flat(17, 17, 1., 0.).unwrap();
        let view = TerrainStreamView {
            camera: [0., 3., 0.],
            radius: 100.,
            lod: TerrainLodView {
                vertical_fov: 1.,
                viewport_height: 1080,
                max_pixels: 2.,
            },
            max_new_chunks: 16,
        };
        let mut cache = TerrainRenderCache::new(&flat, 4).unwrap();
        let mut reference = TerrainRenderCache::new(&flat, 4).unwrap();
        assert_eq!(
            cache
                .update_screen_budgeted(&flat, None, false, view)
                .unwrap()
                .built,
            16
        );
        reference
            .update_screen_budgeted(&flat, None, false, view)
            .unwrap();
        let old: BTreeMap<_, _> = cache.assets().map(|(c, a)| (c, a.id)).collect();
        let mut edited =
            HeightField::new(17, 17, 1., (0..289).map(|i| (i % 7) as f32 * 0.1).collect()).unwrap();
        edited.set_paint_weights(vec![[0, 255, 0, 0]; 289]).unwrap();
        let first = cache
            .update_screen_work_budgeted(&edited, None, true, view, 2)
            .unwrap();
        assert_eq!(first.built, 2);
        assert_eq!(cache.assets().count(), 16);
        assert!(cache.assets().any(|(c, a)| old[&c] == a.id));
        let mut builds = first.built;
        for _ in 0..8 {
            let update = cache
                .update_screen_work_budgeted(&edited, None, false, view, 2)
                .unwrap();
            assert!(update.built <= 2);
            builds += update.built;
        }
        assert_eq!(builds, 16);
        reference
            .update_screen_budgeted(&edited, Some([[0, 0], [16, 16]]), true, view)
            .unwrap();
        let actual: BTreeMap<_, _> = cache.assets().map(|(c, a)| (c, a.id)).collect();
        let expected: BTreeMap<_, _> = reference.assets().map(|(c, a)| (c, a.id)).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn border_normal_updates_keep_resident_chunks_while_budgeted() {
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let view = TerrainStreamView {
            camera: [0.; 3],
            radius: 100.,
            lod: TerrainLodView {
                vertical_fov: 1.,
                viewport_height: 1080,
                max_pixels: 2.,
            },
            max_new_chunks: 4,
        };
        let mut cache = TerrainRenderCache::new(&field, 4).unwrap();
        cache
            .update_screen_budgeted(&field, None, false, view)
            .unwrap();
        let mut normals = TerrainEdgeNormals::new();
        normals.insert([0, 0], [1., 0., 0.]);
        cache.set_edge_normals(normals).unwrap();
        assert_eq!(
            cache
                .update_screen_work_budgeted(&field, None, false, view, 1)
                .unwrap()
                .built,
            1
        );
        assert_eq!(cache.assets().count(), 4);
        assert_eq!(
            cache
                .update_screen_work_budgeted(&field, None, false, view, 1)
                .unwrap()
                .built,
            0
        );
        assert_eq!(
            cache.chunks.chunks.get(&[0, 0]).unwrap().normals[0],
            [1., 0., 0.]
        );
    }

    #[test]
    fn border_sample_diff_handles_insertions_removals_and_equal_values() {
        let old = [
            ([0, 0], [0., 1., 0.]),
            ([0, 1], [0., 1., 0.]),
            ([0, 2], [0., 1., 0.]),
        ]
        .into_iter()
        .collect();
        let new = [
            ([0, 1], [1., 0., 0.]),
            ([0, 2], [0., 1., 0.]),
            ([0, 3], [0., 1., 0.]),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            changed_border_samples(&old, &new).collect::<Vec<_>>(),
            vec![[0, 0], [0, 1], [0, 3]]
        );
        assert_eq!(changed_border_samples(&old, &old).count(), 0);
    }

    #[test]
    fn budgeted_border_comparison_is_atomic_and_matches_synchronous_invalidation() {
        let field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let mut incremental = TerrainChunkCache::new(&field, 4).unwrap();
        let mut synchronous = TerrainChunkCache::new(&field, 4).unwrap();
        for cache in [&mut incremental, &mut synchronous] {
            cache.update(&field, [0.; 3], 100., None).unwrap();
        }
        let old = TerrainEdgeNormalSet::new(
            17,
            17,
            [([0, 0], [0., 1., 0.]), ([0, 4], [0., 1., 0.])].into(),
        )
        .unwrap();
        let new = TerrainEdgeNormalSet::new(
            17,
            17,
            [([0, 4], [1., 0., 0.]), ([16, 9], [0., 0., 1.])].into(),
        )
        .unwrap();
        for cache in [&mut incremental, &mut synchronous] {
            cache.set_shared_edge_normals(old.clone()).unwrap();
            cache.update(&field, [0.; 3], 100., None).unwrap();
        }
        synchronous.set_shared_edge_normals(new.clone()).unwrap();
        assert_eq!(
            incremental
                .set_shared_edge_normals_budgeted(new.clone(), 0)
                .unwrap(),
            (false, 0)
        );
        for _ in 0..2 {
            assert_eq!(
                incremental
                    .set_shared_edge_normals_budgeted(new.clone(), 1)
                    .unwrap(),
                (false, 1)
            );
            assert!(incremental.edge_normals.shares_storage(&old));
            assert!(incremental.pending_dirty.is_empty());
        }
        assert_eq!(
            incremental
                .set_shared_edge_normals_budgeted(new.clone(), 1)
                .unwrap(),
            (true, 1)
        );
        assert!(incremental.edge_normals.shares_storage(&new));
        assert_eq!(incremental.pending_dirty, synchronous.pending_dirty);
        assert_eq!(
            incremental.update(&field, [0.; 3], 100., None).unwrap(),
            synchronous.update(&field, [0.; 3], 100., None).unwrap()
        );
    }

    #[test]
    fn budgeted_border_comparison_restarts_or_cancels_on_replacement() {
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let mut cache = TerrainChunkCache::new(&field, 4).unwrap();
        let first = TerrainEdgeNormalSet::new(
            9,
            9,
            [([0, 0], [0., 1., 0.]), ([0, 1], [0., 1., 0.])].into(),
        )
        .unwrap();
        let replacement = TerrainEdgeNormalSet::new(9, 9, [([8, 8], [1., 0., 0.])].into()).unwrap();
        assert_eq!(
            cache.set_shared_edge_normals_budgeted(first, 1).unwrap(),
            (false, 1)
        );
        assert_eq!(
            cache
                .set_shared_edge_normals_budgeted(replacement.clone(), 1)
                .unwrap(),
            (true, 1)
        );
        assert!(cache.edge_normals.shares_storage(&replacement));
        let empty = TerrainEdgeNormalSet::new(9, 9, Default::default()).unwrap();
        assert_eq!(
            cache.set_shared_edge_normals_budgeted(empty, 0).unwrap(),
            (false, 0)
        );
        assert_eq!(
            cache
                .set_shared_edge_normals_budgeted(replacement, 0)
                .unwrap(),
            (true, 0)
        );
        assert!(cache.border_diff.is_none());
    }

    #[test]
    #[ignore = "synthetic budgeted border comparison benchmark"]
    fn benchmark_budgeted_border_comparison() {
        use std::time::{Duration, Instant};
        let field = HeightField::flat(257, 257, 1., 0.).unwrap();
        let mut normals = TerrainEdgeNormals::new();
        for i in 0..257 {
            for point in [[i, 0], [i, 256], [0, i], [256, i]] {
                normals.insert(point, [0., 1., 0.]);
            }
        }
        let old = TerrainEdgeNormalSet::new(257, 257, normals.clone()).unwrap();
        normals.insert([256, 256], [1., 0., 0.]);
        let new = TerrainEdgeNormalSet::new(257, 257, normals).unwrap();
        for budgeted in [false, true] {
            let mut cache = TerrainChunkCache::new(&field, 16).unwrap();
            let mut total = Duration::ZERO;
            let mut peak = Duration::ZERO;
            let mut steps = Vec::new();
            for _ in 0..1000 {
                cache.set_shared_edge_normals(old.clone()).unwrap();
                if budgeted {
                    loop {
                        let start = Instant::now();
                        let (complete, _) = cache
                            .set_shared_edge_normals_budgeted(new.clone(), 64)
                            .unwrap();
                        let elapsed = start.elapsed();
                        total += elapsed;
                        peak = peak.max(elapsed);
                        steps.push(elapsed);
                        if complete {
                            break;
                        }
                    }
                } else {
                    let start = Instant::now();
                    cache.set_shared_edge_normals(new.clone()).unwrap();
                    let elapsed = start.elapsed();
                    total += elapsed;
                    peak = peak.max(elapsed);
                    steps.push(elapsed);
                }
            }
            steps.sort_unstable();
            eprintln!("1,024 coordinates, 1,000 publications, budgeted={budgeted}: total={total:?}, p95 step={:?}, peak={peak:?}", steps[steps.len() * 95 / 100]);
        }
    }

    #[test]
    #[ignore = "synthetic terrain border comparison benchmark"]
    fn benchmark_equal_border_comparisons() {
        use std::{hint::black_box, time::Instant};
        let field = HeightField::flat(257, 257, 1., 0.).unwrap();
        let mut normals = TerrainEdgeNormals::new();
        for i in 0..257 {
            for point in [[i, 0], [i, 256], [0, i], [256, i]] {
                normals.insert(point, [0., 1., 0.]);
            }
        }
        let a = TerrainEdgeNormalSet::new(257, 257, normals.clone()).unwrap();
        let b = TerrainEdgeNormalSet::new(257, 257, normals).unwrap();
        for shared in [false, true] {
            let mut cache = TerrainChunkCache::new(&field, 16).unwrap();
            cache.set_shared_edge_normals(a.clone()).unwrap();
            let start = Instant::now();
            for _ in 0..1000 {
                if shared {
                    black_box(cache.set_shared_edge_normals(b.clone()).unwrap());
                    black_box(cache.set_shared_edge_normals(a.clone()).unwrap());
                } else {
                    for _ in 0..3 {
                        black_box(black_box(&a) == black_box(&b));
                    }
                    for _ in 0..3 {
                        black_box(black_box(&b) == black_box(&a));
                    }
                }
            }
            eprintln!(
                "1,024 border samples, 2,000 equal publications, shared={shared}: {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn border_normal_changes_invalidate_only_incident_chunks() {
        let field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let mut cache = TerrainChunkCache::new(&field, 4).unwrap();
        cache.update(&field, [0.; 3], 100., None).unwrap();
        let mut normals = TerrainEdgeNormals::new();
        normals.insert([0, 4], [1., 0., 0.]);
        assert!(cache.set_edge_normals(normals.clone()).unwrap());
        assert_eq!(cache.pending_dirty, [[0, 0], [0, 1]].into_iter().collect());
        assert_eq!(cache.update(&field, [0.; 3], 100., None).unwrap().built, 2);
        normals.insert([16, 9], [0., 0., 1.]);
        assert!(cache.set_edge_normals(normals).unwrap());
        assert_eq!(cache.pending_dirty, [[3, 2]].into_iter().collect());
        assert!(cache.set_edge_normals(TerrainEdgeNormals::new()).unwrap());
        assert_eq!(
            cache.pending_dirty,
            [[0, 0], [0, 1], [3, 2]].into_iter().collect()
        );
        assert_eq!(cache.update(&field, [0.; 3], 100., None).unwrap().built, 3);
    }

    #[test]
    #[ignore = "synthetic border normal invalidation benchmark"]
    fn benchmark_targeted_border_invalidation() {
        use std::time::Instant;
        let field = HeightField::flat(257, 257, 1., 0.).unwrap();
        for targeted in [false, true] {
            let mut cache = TerrainChunkCache::new(&field, 16).unwrap();
            cache.update(&field, [0.; 3], 1000., None).unwrap();
            let start = Instant::now();
            let mut builds = 0;
            for _ in 0..5 {
                let mut normals = TerrainEdgeNormals::new();
                normals.insert([0, 8], [1., 0., 0.]);
                cache.set_edge_normals(normals).unwrap();
                if !targeted {
                    cache.pending_dirty.extend(cache.chunks.keys().copied());
                }
                builds += cache.update(&field, [0.; 3], 1000., None).unwrap().built;
                cache.set_edge_normals(TerrainEdgeNormals::new()).unwrap();
                if !targeted {
                    cache.pending_dirty.extend(cache.chunks.keys().copied());
                }
                builds += cache.update(&field, [0.; 3], 1000., None).unwrap().built;
            }
            eprintln!(
                "256 resident chunks, targeted={targeted}, builds={builds}, elapsed={:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn lod_changes_converge_with_a_build_budget() {
        let field = HeightField::new(
            65,
            65,
            1.,
            (0..65 * 65).map(|i| (i as f32 * 0.31).sin()).collect(),
        )
        .unwrap();
        let near = TerrainStreamView {
            camera: [0., 2., 0.],
            radius: 500.,
            lod: TerrainLodView {
                vertical_fov: 1.,
                viewport_height: 1080,
                max_pixels: 2.,
            },
            max_new_chunks: 16,
        };
        let far = TerrainStreamView {
            camera: [0., 2000., 0.],
            ..near
        };
        let mut full = TerrainRenderCache::new(&field, 16).unwrap();
        let mut bounded = TerrainRenderCache::new(&field, 16).unwrap();
        full.update_screen_budgeted(&field, None, false, near)
            .unwrap();
        bounded
            .update_screen_budgeted(&field, None, false, near)
            .unwrap();
        let expected = full
            .update_screen_budgeted(&field, None, false, far)
            .unwrap()
            .built;
        assert!(expected > 1);
        let mut built = 0;
        for _ in 0..=16 {
            let update = bounded
                .update_screen_work_budgeted(&field, None, false, far, 1)
                .unwrap();
            assert!(update.built <= 1);
            built += update.built;
        }
        assert_eq!(built, expected);
        assert_eq!(
            full.assets()
                .map(|(c, a)| (c, a.id))
                .collect::<BTreeMap<_, _>>(),
            bounded.assets().map(|(c, a)| (c, a.id)).collect()
        );
    }

    #[test]
    #[ignore = "Synthetic terrain rebuild timing benchmark"]
    fn terrain_rebuild_work_budget_benchmark() {
        use std::time::Instant;
        let flat = HeightField::flat(257, 257, 1., 0.).unwrap();
        let edited = HeightField::new(
            257,
            257,
            1.,
            (0..257 * 257).map(|i| (i as f32 * 0.013).sin()).collect(),
        )
        .unwrap();
        let view = TerrainStreamView {
            camera: [0., 10., 0.],
            radius: 500.,
            lod: TerrainLodView {
                vertical_fov: 1.,
                viewport_height: 1080,
                max_pixels: 2.,
            },
            max_new_chunks: 64,
        };
        let mut full = TerrainRenderCache::new(&flat, 32).unwrap();
        let mut bounded = TerrainRenderCache::new(&flat, 32).unwrap();
        full.update_screen_budgeted(&flat, None, false, view)
            .unwrap();
        bounded
            .update_screen_budgeted(&flat, None, false, view)
            .unwrap();
        let dirty = Some([[0, 0], [256, 256]]);
        let start = Instant::now();
        let all = full
            .update_screen_budgeted(&edited, dirty, false, view)
            .unwrap();
        let full_time = start.elapsed();
        let start = Instant::now();
        let mut peak = std::time::Duration::ZERO;
        let mut builds = 0;
        let mut steps = 0;
        loop {
            let step = Instant::now();
            let update = bounded
                .update_screen_work_budgeted(
                    &edited,
                    if steps == 0 { dirty } else { None },
                    false,
                    view,
                    4,
                )
                .unwrap();
            peak = peak.max(step.elapsed());
            builds += update.built;
            steps += 1;
            assert!(update.built <= 4);
            if update.built == 0 {
                break;
            }
            assert!(steps <= 64);
        }
        let total = start.elapsed();
        assert_eq!(builds, all.built);
        assert_eq!(
            full.assets()
                .map(|(c, a)| (c, a.id))
                .collect::<BTreeMap<_, _>>(),
            bounded.assets().map(|(c, a)| (c, a.id)).collect()
        );
        eprintln!("Terrain rebuild fixture: full {full_time:?}, {builds} builds over {steps} budgeted calls, peak {peak:?}, total {total:?}");
    }

    #[test]
    #[ignore = "Synthetic terrain surface preparation benchmark"]
    fn terrain_surface_preparation_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut field = HeightField::flat(257, 257, 1., 0.).unwrap();
        field
            .set_paint_weights(vec![[128, 127, 0, 0]; 257 * 257])
            .unwrap();
        let start = Instant::now();
        let mesh = black_box(field.to_mesh().unwrap());
        let full = start.elapsed();
        let start = Instant::now();
        let surface = black_box(TerrainSurface::new(&field).unwrap());
        let surface_time = start.elapsed();
        assert_eq!(surface.materials, mesh.materials());
        assert_eq!(surface.textures, mesh.textures());
        assert_eq!(surface.material_textures, mesh.material_textures());
        eprintln!("Painted terrain preparation: full mesh {full:?}, surface only {surface_time:?}");
    }

    #[test]
    fn screen_cache_reuses_errors_and_invalidates_height_edits() {
        let flat = HeightField::flat(9, 9, 1., 0.).unwrap();
        let mut heights = vec![0.; 81];
        heights[4 * 9 + 3] = 2.;
        let rough = HeightField::new(9, 9, 1., heights).unwrap();
        let view = TerrainLodView {
            vertical_fov: 1.,
            viewport_height: 1080,
            max_pixels: 1.,
        };
        let mut cache = TerrainChunkCache::new(&flat, 8).unwrap();
        cache
            .update_screen(&flat, [0., 10., 0.], 20., None, view)
            .unwrap();
        assert_eq!(cache.chunks().next().unwrap().lod, 3);
        assert_eq!(cache.errors.len(), 1);
        let same = cache
            .update_screen(&flat, [0., 10., 0.], 20., None, view)
            .unwrap();
        assert_eq!(same.built, 0);
        cache
            .update_screen(&rough, [0., 10., 0.], 20., Some([[3, 4], [3, 4]]), view)
            .unwrap();
        assert_eq!(cache.chunks().next().unwrap().lod, 0);
        assert!(cache.errors[&[0, 0]].errors[1] > 0.);
        assert!(cache
            .update_screen(
                &rough,
                [0.; 3],
                20.,
                None,
                TerrainLodView {
                    max_pixels: f32::NAN,
                    ..view
                }
            )
            .is_err());
        assert_eq!(cache.chunks().next().unwrap().lod, 0);
    }

    #[test]
    fn nearby_coordinates_cover_all_intersecting_tiles() {
        let field = HeightField::flat(70, 35, 2., 0.).unwrap();
        let grid = TerrainChunkGrid::new(&field, 8).unwrap();
        for camera in [[0.; 3], [-69., 0., -34.], [300., 0., 300.], [16., 0., 0.]] {
            for radius in [0., 1., 16., 100.] {
                let near: HashSet<_> = grid.coordinates_near(camera, radius).collect();
                for coord in grid.coordinates() {
                    let [a, b] = grid.range(coord).unwrap();
                    let mut distance = 0f32;
                    for (axis, size) in [(0, 70), (1, 35)] {
                        let min = (a[axis] as f32 - (size - 1) as f32 * 0.5) * 2.;
                        let max = (b[axis] as f32 - (size - 1) as f32 * 0.5) * 2.;
                        let v = camera[axis * 2];
                        distance += (v - v.clamp(min, max)).powi(2);
                    }
                    if distance.sqrt() <= radius {
                        assert!(near.contains(&coord), "{coord:?}");
                    }
                }
            }
        }
    }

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
    fn shared_surfaces_match_inputs_and_reject_stale_paint() {
        let field = HeightField::flat(17, 17, 1., 0.).unwrap();
        let surface = Arc::new(TerrainSurface::new(&field).unwrap());
        let mut sculpted = field.clone();
        sculpted
            .sculpt(
                [0., 0.],
                crate::Brush {
                    mode: crate::BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        assert!(surface.matches_field(&sculpted));
        let mut cache = TerrainRenderCache::with_surface(&field, 8, Arc::clone(&surface)).unwrap();
        let other = TerrainRenderCache::with_surface(&field, 8, Arc::clone(&surface)).unwrap();
        assert!(Arc::ptr_eq(
            &cache.shared_surface(),
            &other.shared_surface()
        ));
        let mut painted = field.clone();
        painted.paint([0., 0.], 3., 1., 1).unwrap();
        assert!(!surface.matches_field(&painted));
        assert!(TerrainRenderCache::with_surface(&painted, 8, Arc::clone(&surface)).is_err());
        let view = TerrainStreamView {
            camera: [0.; 3],
            radius: 100.,
            max_new_chunks: 16,
            lod: TerrainLodView {
                vertical_fov: 1.,
                viewport_height: 1080,
                max_pixels: 2.,
            },
        };
        assert!(cache
            .update_screen_work_budgeted_with_surface(
                &painted,
                None,
                Some(Arc::clone(&surface)),
                view,
                1,
            )
            .is_err());
        assert!(Arc::ptr_eq(&cache.shared_surface(), &surface));
        assert_eq!(
            cache
                .update_screen_work_budgeted_with_surface(&field, None, None, view, 16)
                .unwrap()
                .built,
            4
        );
        let replacement = Arc::new(TerrainSurface::new(&painted).unwrap());
        let first = cache
            .update_screen_work_budgeted_with_surface(
                &painted,
                None,
                Some(Arc::clone(&replacement)),
                view,
                1,
            )
            .unwrap();
        assert_eq!(first.built, 1);
        assert!(Arc::ptr_eq(&cache.shared_surface(), &replacement));
        let mut remaining = 0;
        for _ in 0..3 {
            remaining += cache
                .update_screen_work_budgeted_with_surface(&painted, None, None, view, 1)
                .unwrap()
                .built;
        }
        assert_eq!(remaining, 3);
    }

    #[test]
    fn implicit_terrain_weights_match_explicit_surface_bakes() {
        let mut implicit = HeightField::flat(33, 17, 1., 0.).unwrap();
        implicit
            .set_layer_texture(0, Some(Texture::new(1, 1, vec![30, 90, 40, 255]).unwrap()))
            .unwrap();
        implicit
            .set_normal_layer(
                0,
                Some(Texture::new(1, 1, vec![128, 128, 255, 255]).unwrap()),
            )
            .unwrap();
        implicit
            .set_roughness_layer(0, Some(Texture::new(1, 1, vec![70, 0, 0, 255]).unwrap()))
            .unwrap();
        let mut explicit = implicit.clone();
        explicit
            .set_paint_weights(vec![super::super::DEFAULT_TERRAIN_WEIGHTS; 33 * 17])
            .unwrap();
        let bake = |field: &HeightField| {
            let mut bake = TerrainSurfaceBake::new(field);
            while !bake.step(7).unwrap() {}
            bake.finish().unwrap()
        };
        let a = bake(&implicit);
        let b = bake(&explicit);
        assert_eq!(a.textures, b.textures);
        assert_eq!(a.materials, b.materials);
        assert_eq!(a.normal_textures, b.normal_textures);
        assert_eq!(a.metallic_roughness_textures, b.metallic_roughness_textures);
    }

    #[test]
    fn terrain_weight_textures_consume_surface_rows() {
        let mut field = HeightField::flat(33, 17, 1., 0.).unwrap();
        field
            .set_layer_texture(0, Some(Texture::new(1, 1, vec![30, 90, 40, 255]).unwrap()))
            .unwrap();
        let mut bake = TerrainSurfaceBake::new(&field);
        assert_eq!(bake.remaining_rows(), layers::PREVIEW_SIDE + 17);
        assert!(!bake.step(layers::PREVIEW_SIDE).unwrap());
        assert_eq!(bake.remaining_rows(), 17);
        assert!(!bake.step(16).unwrap());
        assert!(bake.step(1).unwrap());
        let surface = bake.finish().unwrap();
        assert!(surface.textures[1]
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == super::super::DEFAULT_TERRAIN_WEIGHTS));
    }

    #[test]
    fn incremental_surface_bakes_match_complete_bakes() {
        let mut field = HeightField::flat(33, 17, 1., 0.).unwrap();
        field.paint([0., 0.], 5., 1., 1).unwrap();
        for mode in 0..3 {
            if mode == 1 {
                field
                    .set_layer_texture(1, Some(Texture::new(1, 1, vec![20, 80, 30, 255]).unwrap()))
                    .unwrap();
            }
            if mode == 2 {
                field
                    .set_normal_layer(
                        1,
                        Some(Texture::new(1, 1, vec![128, 128, 255, 255]).unwrap()),
                    )
                    .unwrap();
                field
                    .set_roughness_layer(1, Some(Texture::new(1, 1, vec![70, 0, 0, 255]).unwrap()))
                    .unwrap();
            }
            let expected = TerrainSurface::new(&field).unwrap();
            for rows in [1, 17, 256] {
                let mut bake = TerrainSurfaceBake::new(&field);
                assert!(!bake.step(0).unwrap());
                while !bake.step(rows).unwrap() {}
                let actual = bake.finish().unwrap();
                assert_eq!(actual.materials, expected.materials);
                assert_eq!(actual.material_textures, expected.material_textures);
                assert_eq!(actual.normal_textures, expected.normal_textures);
                assert_eq!(
                    actual.metallic_roughness_textures,
                    expected.metallic_roughness_textures
                );
                assert_eq!(actual.textures.len(), expected.textures.len());
                for (a, b) in actual.textures.iter().zip(&expected.textures) {
                    assert_eq!(a.content_id(), b.content_id());
                    assert_eq!(a.pixels(), b.pixels());
                }
            }
        }
        assert!(TerrainSurfaceBake::new(&field).finish().is_err());
        assert!(
            TerrainSurfaceBake::new(&HeightField::flat(3, 3, 1., 0.).unwrap())
                .finish()
                .is_ok()
        );
    }

    #[test]
    #[ignore = "synthetic incremental terrain bake benchmark"]
    fn benchmark_incremental_surface_bakes() {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        let mut field = HeightField::flat(257, 257, 1., 0.).unwrap();
        field
            .set_paint_weights(vec![[128, 127, 0, 0]; 257 * 257])
            .unwrap();
        field
            .set_layer_texture(1, Some(Texture::new(1, 1, vec![20, 80, 30, 255]).unwrap()))
            .unwrap();
        field
            .set_normal_layer(
                1,
                Some(Texture::new(1, 1, vec![128, 128, 255, 255]).unwrap()),
            )
            .unwrap();
        field
            .set_roughness_layer(1, Some(Texture::new(1, 1, vec![70, 0, 0, 255]).unwrap()))
            .unwrap();
        for rows in [usize::MAX, 8] {
            let total = Instant::now();
            let mut bake = TerrainSurfaceBake::new(&field);
            let mut peak = Duration::ZERO;
            let mut steps = 0;
            loop {
                let start = Instant::now();
                let done = bake.step(rows).unwrap();
                peak = peak.max(start.elapsed());
                steps += 1;
                if done {
                    break;
                }
            }
            let start = Instant::now();
            black_box(bake.finish().unwrap());
            eprintln!(
                "rows={rows}, steps={steps}, peak={peak:?}, assembly={:?}, total={:?}",
                start.elapsed(),
                total.elapsed()
            );
        }
    }

    #[test]
    #[ignore = "synthetic terrain surface sharing benchmark"]
    fn benchmark_shared_terrain_surfaces() {
        use std::{hint::black_box, time::Instant};
        let mut field = HeightField::flat(257, 257, 1., 0.).unwrap();
        field
            .set_paint_weights(vec![[128, 127, 0, 0]; 257 * 257])
            .unwrap();
        for shared in [false, true] {
            let start = Instant::now();
            let surface = shared.then(|| Arc::new(TerrainSurface::new(&field).unwrap()));
            let caches: Vec<_> = (0..12)
                .map(|_| match &surface {
                    Some(surface) => {
                        TerrainRenderCache::with_surface(&field, 16, Arc::clone(surface)).unwrap()
                    }
                    None => TerrainRenderCache::new(&field, 16).unwrap(),
                })
                .collect();
            black_box(&caches);
            eprintln!(
                "12 painted 257x257 terrain instances, shared={shared}: {:?}",
                start.elapsed()
            );
        }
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
