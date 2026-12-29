//! Regular, Y-up heightfields for editable terrain previews.
use crate::{Mesh, Scene, Texture};
use std::{collections::HashSet, fmt::Write, sync::Arc};

#[path = "terrain_chunks.rs"]
mod chunks;
#[path = "terrain_generation.rs"]
mod generation;
#[path = "terrain_layers.rs"]
mod layers;
#[path = "terrain_maps.rs"]
mod maps;
#[path = "terrain_paths.rs"]
mod paths;
#[path = "terrain_pgm.rs"]
mod pgm;
#[path = "terrain_seams.rs"]
mod seams;
pub use chunks::{
    TerrainChunk, TerrainChunkCache, TerrainChunkGrid, TerrainChunkUpdate, TerrainLodView,
    TerrainRenderCache, TerrainStreamView, TerrainSurface, TerrainSurfaceBake, TerrainSurfaceKey,
};
pub use generation::TerrainNoise;
pub use pgm::{TerrainHeightTile, TiledHeightmap};
pub use seams::{
    TerrainEdgeNormalSet, TerrainEdgeNormals, TerrainPaintResult, TerrainPaintSeamReport,
    TerrainSculptResult, TerrainSeamBake, TerrainSeamNormalSets, TerrainSeamNormals,
    TerrainSeamPolicy, TerrainSeamPublisher, TerrainSeamReport, TerrainSeamSetup,
    TerrainStitchResult,
};

pub const MAX_TERRAIN_SIDE: usize = 257;
pub const MAX_TERRAIN_LAYER_SIDE: u32 = 256;
// Seam analysis currently processes at most this many selected tiles per operation.
const MAX_TERRAIN_OPERATION_TILES: usize = 256;
const DEFAULT_TERRAIN_WEIGHTS: [u8; 4] = [255, 0, 0, 0];

/// Find a conservative interval on a monotonic grid axis. The brush's exact
/// distance test still decides which samples are edited.
fn brush_axis_range(
    count: usize,
    delta: impl Fn(usize) -> f64,
    radius: f64,
) -> std::ops::Range<usize> {
    let search = |predicate: &dyn Fn(f64) -> bool| {
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if predicate(delta(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    };
    // Allow for rounding in the single precision distance calculation.
    let radius = radius * (1. + 4. * f64::from(f32::EPSILON));
    search(&|d| d < -radius)..search(&|d| d <= radius)
}

fn local_brush_axis(
    count: usize,
    spacing: f32,
    center: f32,
    radius: f32,
) -> std::ops::Range<usize> {
    brush_axis_range(
        count,
        |i| f64::from((i as f32 - (count - 1) as f32 * 0.5) * spacing - center),
        f64::from(radius),
    )
}

fn terrain_weight(weights: Option<&[[u8; 4]]>, index: usize) -> [u8; 4] {
    weights.map_or(DEFAULT_TERRAIN_WEIGHTS, |weights| weights[index])
}
pub const TERRAIN_LAYER_COLORS: [[f32; 3]; 4] = [
    [0.65, 0.65, 0.65], // base
    [0.16, 0.32, 0.09], // grass
    [0.32, 0.17, 0.08], // soil
    [0.30, 0.31, 0.33], // rock
];

#[derive(Clone, Debug, PartialEq)]
pub struct HeightField {
    width: usize,
    depth: usize,
    spacing: f32,
    heights: Arc<[f32]>,
    paint: Option<Arc<[[u8; 4]]>>,
    layers: [Option<Arc<Texture>>; 4],
    normal_layers: [Option<Arc<Texture>>; 4],
    roughness_layers: [Option<Arc<Texture>>; 4],
    layer_tiles: u8,
}

/// Immutable height samples and grid metadata without paint or material layers.
#[derive(Clone, Debug)]
pub struct TerrainHeightSnapshot {
    width: usize,
    depth: usize,
    spacing: f32,
    heights: Arc<[f32]>,
}

impl TerrainHeightSnapshot {
    pub fn dimensions(&self) -> (usize, usize, f32) {
        (self.width, self.depth, self.spacing)
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn matches_field(&self, field: &HeightField) -> bool {
        self.dimensions() == field.dimensions() && Arc::ptr_eq(&self.heights, &field.heights)
    }

    pub(crate) fn account_heap(&self, heap: &mut crate::memory::HeapEstimate) {
        heap.shared(
            self.heights.as_ptr() as usize,
            std::mem::size_of_val(&*self.heights),
        );
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerrainAsset {
    /// Content ID of the mesh generated from this heightfield.
    pub mesh: u64,
    pub field: HeightField,
}

impl HeightField {
    /// Capture height data without retaining paint or material layers.
    pub fn height_snapshot(&self) -> TerrainHeightSnapshot {
        TerrainHeightSnapshot {
            width: self.width,
            depth: self.depth,
            spacing: self.spacing,
            heights: self.heights.clone(),
        }
    }

    /// Fast identity check for immutable shared backing storage. A false result
    /// may still describe equal values, but indicates a cache should refresh.
    pub fn shares_storage(&self, other: &Self) -> bool {
        fn same<T: ?Sized>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        self.width == other.width
            && self.depth == other.depth
            && self.spacing == other.spacing
            && self.layer_tiles == other.layer_tiles
            && Arc::ptr_eq(&self.heights, &other.heights)
            && same(&self.paint, &other.paint)
            && self
                .layers
                .iter()
                .zip(&other.layers)
                .all(|(a, b)| same(a, b))
            && self
                .normal_layers
                .iter()
                .zip(&other.normal_layers)
                .all(|(a, b)| same(a, b))
            && self
                .roughness_layers
                .iter()
                .zip(&other.roughness_layers)
                .all(|(a, b)| same(a, b))
    }

    pub(crate) fn account_heap(&self, heap: &mut crate::memory::HeapEstimate) {
        heap.shared(
            self.heights.as_ptr() as usize,
            std::mem::size_of_val(&*self.heights),
        );
        if let Some(paint) = &self.paint {
            heap.shared(paint.as_ptr() as usize, std::mem::size_of_val(&**paint));
        }
        for layer in self
            .layers
            .iter()
            .chain(&self.normal_layers)
            .chain(&self.roughness_layers)
            .flatten()
        {
            if heap.shared(Arc::as_ptr(layer) as usize, std::mem::size_of::<Texture>()) {
                layer.account_heap(heap);
            }
        }
    }
}

/// A hit against the rendered heightfield triangles, in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainHit {
    pub object: u64,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub distance: f32,
}

// Each run contains a nonzero u32 count followed by a u32 value, both in hex.
// Only use runs when the complete tagged representation is smaller than raw hex.
fn encode_runs(
    values: impl IntoIterator<Item = u32>,
    count: usize,
    tag_bytes: usize,
) -> Option<String> {
    let mut runs = String::new();
    let mut values = values.into_iter();
    let mut value = values.next()?;
    let mut length = 1u32;
    for next in values {
        if next == value {
            length += 1;
        } else {
            if runs.len() + 16 + tag_bytes >= count * 8 {
                return None;
            }
            write!(&mut runs, "{length:08x}{value:08x}").ok()?;
            value = next;
            length = 1;
        }
    }
    write!(&mut runs, "{length:08x}{value:08x}").ok()?;
    (runs.len() + tag_bytes < count * 8).then_some(runs)
}

fn decode_runs(data: &str, count: usize) -> Result<Vec<u32>, String> {
    let invalid = || "Invalid terrain run data".to_string();
    if !data.is_ascii()
        || data.is_empty()
        || !data.len().is_multiple_of(16)
        || data.len() / 16 > count
    {
        return Err(invalid());
    }
    let mut values = Vec::with_capacity(count);
    for chunk in data.as_bytes().as_chunks::<16>().0 {
        let number = |bytes: &[u8]| {
            u32::from_str_radix(std::str::from_utf8(bytes).map_err(|_| invalid())?, 16)
                .map_err(|_| invalid())
        };
        let length = number(&chunk[..8])? as usize;
        let value = number(&chunk[8..])?;
        if length == 0 || length > count - values.len() {
            return Err(invalid());
        }
        values.resize(values.len() + length, value);
    }
    if values.len() != count {
        return Err(invalid());
    }
    Ok(values)
}

impl TerrainAsset {
    /// Standalone terrain documents are bounded independently of scene files.
    pub const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;

    /// Encode a reusable terrain field with its generated mesh identity.
    pub fn encode_document(&self) -> Result<String, String> {
        if self.field.to_mesh()?.content_id() != self.mesh {
            return Err("Terrain heightfield does not match its mesh".into());
        }
        let mut text = String::from("gana-terrain 1\n");
        self.encode(&mut text)?;
        if text.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Terrain document exceeds the 8 MiB limit".into());
        }
        Ok(text)
    }

    /// Decode one bounded terrain document and verify its mesh identity.
    pub fn decode_document(text: &str) -> Result<Self, String> {
        if text.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Terrain document exceeds the 8 MiB limit".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-terrain 1") {
            return Err("Unsupported terrain document".into());
        }
        let line = lines.next().ok_or("Missing terrain record")?;
        if !line.starts_with("terrain ") || lines.next().is_some() {
            return Err("Invalid terrain document".into());
        }
        let terrain = Self::decode(line)?;
        if terrain.field.to_mesh()?.content_id() != terrain.mesh {
            return Err("Terrain heightfield does not match its mesh".into());
        }
        Ok(terrain)
    }

    pub fn save_document(&self, path: &std::path::Path) -> Result<(), String> {
        crate::scene_io::save_text(path, &self.encode_document()?)
    }

    pub fn load_document(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(Self::MAX_DOCUMENT_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Self::decode_document(&text)
    }

    pub(crate) fn encode(&self, out: &mut String) -> Result<(), String> {
        self.encode_measured(out).map(|_| ())
    }

    /// Return the encoded height, paint and layer bytes, including their tags.
    pub(crate) fn encode_measured(&self, out: &mut String) -> Result<[usize; 3], String> {
        let (width, depth, spacing) = self.field.dimensions();
        write!(out, "terrain {} {width} {depth} {spacing} ", self.mesh)
            .map_err(|e| e.to_string())?;
        let start = out.len();
        if let Some(runs) = encode_runs(
            self.field.heights().iter().map(|h| h.to_bits()),
            width * depth,
            4,
        ) {
            out.push_str("rle ");
            out.push_str(&runs);
        } else {
            for height in self.field.heights() {
                write!(out, "{:08x}", height.to_bits()).map_err(|e| e.to_string())?;
            }
        }
        let heights = out.len() - start;
        let start = out.len();
        if let Some(weights) = &self.field.paint {
            if let Some(runs) = encode_runs(
                weights.iter().map(|p| u32::from_be_bytes(*p)),
                weights.len(),
                4,
            ) {
                out.push_str(" paint-rle ");
                out.push_str(&runs);
            } else {
                out.push_str(" paint ");
                for pixel in weights.iter() {
                    for weight in pixel {
                        write!(out, "{weight:02x}").map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        let paint = out.len() - start;
        let start = out.len();
        if self.field.layer_tiles != 4 {
            write!(out, " tiling {}", self.field.layer_tiles).map_err(|e| e.to_string())?;
        }
        layers::encode(&self.field.layers, "layers", out)?;
        layers::encode(&self.field.normal_layers, "normal-layers", out)?;
        layers::encode(&self.field.roughness_layers, "roughness-layers", out)?;
        let layers = out.len() - start;
        out.push('\n');
        Ok([heights, paint, layers])
    }

    pub(crate) fn decode(line: &str) -> Result<Self, String> {
        let fail = || "Invalid terrain record".to_string();
        let mut parts = line.split_whitespace().skip(1);
        let mesh = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let width: usize = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let depth: usize = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let spacing = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let first = parts.next().ok_or_else(fail)?;
        if !(2..=MAX_TERRAIN_SIDE).contains(&width) || !(2..=MAX_TERRAIN_SIDE).contains(&depth) {
            return Err(fail());
        }
        let bits = if first == "rle" {
            decode_runs(parts.next().ok_or_else(fail)?, width * depth)?
        } else {
            if !first.is_ascii() || first.len() != width * depth * 8 {
                return Err(fail());
            }
            first
                .as_bytes()
                .as_chunks::<8>()
                .0
                .iter()
                .map(|chunk| {
                    u32::from_str_radix(std::str::from_utf8(chunk).map_err(|_| fail())?, 16)
                        .map_err(|_| fail())
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        let heights = bits.into_iter().map(f32::from_bits).collect();
        let mut field = HeightField::new(width, depth, spacing, heights)?;
        let mut tag = parts.next();
        if matches!(tag, Some("paint" | "paint-rle")) {
            let data = parts.next().ok_or_else(fail)?;
            let weights = if tag == Some("paint-rle") {
                decode_runs(data, width * depth)?
                    .into_iter()
                    .map(u32::to_be_bytes)
                    .collect::<Vec<_>>()
            } else {
                if !data.is_ascii() || data.len() != width * depth * 8 {
                    return Err(fail());
                }
                data.as_bytes()
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|chunk| {
                        let mut pixel = [0; 4];
                        for i in 0..4 {
                            pixel[i] = u8::from_str_radix(
                                std::str::from_utf8(&chunk[i * 2..i * 2 + 2])
                                    .map_err(|_| fail())?,
                                16,
                            )
                            .map_err(|_| fail())?;
                        }
                        Ok(pixel)
                    })
                    .collect::<Result<Vec<_>, String>>()?
            };
            if weights
                .iter()
                .any(|pixel| pixel.iter().map(|&v| u16::from(v)).sum::<u16>() != 255)
            {
                return Err(fail());
            }
            field.paint = Some(weights.into());
            tag = parts.next();
        }
        if tag == Some("tiling") {
            let tiles: u8 = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
            if !(1..=16).contains(&tiles) {
                return Err(fail());
            }
            field.layer_tiles = tiles;
            tag = parts.next();
        }
        let mut seen = [false; 3];
        while let Some(current) = tag {
            let (index, target) = match current {
                "layers" => (0, &mut field.layers),
                "normal-layers" => (1, &mut field.normal_layers),
                "roughness-layers" => (2, &mut field.roughness_layers),
                _ => return Err(fail()),
            };
            if seen[index] {
                return Err(fail());
            }
            seen[index] = true;
            *target = layers::decode(&mut parts)?;
            tag = parts.next();
        }
        Ok(Self { mesh, field })
    }
}

impl Scene {
    /// Add a loaded terrain document and its generated mesh to the scene.
    /// Existing identical fields are shared. Conflicting fields are rejected.
    pub fn add_terrain_asset(
        &mut self,
        name: String,
        terrain: TerrainAsset,
    ) -> Result<u64, String> {
        let mesh = terrain.field.to_mesh()?;
        if mesh.content_id() != terrain.mesh {
            return Err("Terrain heightfield does not match its mesh".into());
        }
        let exists = self.terrains.iter().find(|t| t.mesh == terrain.mesh);
        if exists.is_some_and(|t| t != &terrain) {
            return Err("Terrain conflicts with an existing terrain".into());
        }

        let is_new = exists.is_none();
        let id = self.add_asset(crate::MeshAsset::new(name, mesh)?)?;
        if is_new {
            self.terrains.push(terrain);
        }
        Ok(id)
    }

    /// Find the nearest terrain hit along a world-space ray. Distance is in world units.
    pub fn terrain_raycast(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        exclude: Option<u64>,
    ) -> Result<Option<TerrainHit>, String> {
        self.terrain_surface_index()?
            .raycast(origin, direction, max_distance, exclude)
    }

    pub fn terrain(&self, mesh: u64) -> Option<&HeightField> {
        self.terrains
            .iter()
            .find(|t| t.mesh == mesh)
            .map(|t| &t.field)
    }

    pub(crate) fn validate_terrains(&self) -> Result<(), String> {
        let assets: std::collections::HashMap<_, _> =
            self.assets.iter().map(|asset| (asset.id, asset)).collect();
        let mut seen = HashSet::new();
        for terrain in &self.terrains {
            if !seen.insert(terrain.mesh) {
                return Err("Duplicate terrain asset".into());
            }
            let asset = assets.get(&terrain.mesh).ok_or("Missing terrain mesh")?;
            if terrain.field.to_mesh()?.content_id() != asset.id {
                return Err("Terrain heightfield does not match its mesh".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushMode {
    Raise,
    Lower,
    Smooth,
    Flatten,
}

#[derive(Clone, Copy, Debug)]
pub struct Brush {
    pub mode: BrushMode,
    pub radius: f32,
    /// Height change per application, or blend strength for smooth/flatten.
    pub strength: f32,
}

// The caller validates the layer and alpha. Preserve an exact sum of 255.
fn blend_paint_weights(old: [u8; 4], layer: usize, alpha: f32) -> [u8; 4] {
    let target = (f32::from(old[layer]) + (255. - f32::from(old[layer])) * alpha).round() as u8;
    if target == old[layer] {
        return old;
    }
    let remaining = 255 - u16::from(target);
    let old_remaining = 255 - u16::from(old[layer]);
    let mut next = [0u8; 4];
    next[layer] = target;
    let mut assigned = 0u16;
    let mut largest = (layer + 1) % 4;
    for i in 0..4 {
        if i == layer {
            continue;
        }
        if old[i] > old[largest] {
            largest = i;
        }
        let value = u16::from(old[i]) * remaining / old_remaining;
        next[i] = value as u8;
        assigned += value;
    }
    next[largest] += (remaining - assigned) as u8;
    next
}

impl HeightField {
    pub fn new(
        width: usize,
        depth: usize,
        spacing: f32,
        heights: Vec<f32>,
    ) -> Result<Self, String> {
        if !(2..=MAX_TERRAIN_SIDE).contains(&width)
            || !(2..=MAX_TERRAIN_SIDE).contains(&depth)
            || !(0.01..=1000.).contains(&spacing)
            || heights.len() != width * depth
            || heights.iter().any(|h| !h.is_finite() || h.abs() > 10000.)
        {
            return Err("Invalid heightfield dimensions, spacing or heights".into());
        }
        Ok(Self {
            width,
            depth,
            spacing,
            heights: heights.into(),
            paint: None,
            layers: Default::default(),
            normal_layers: Default::default(),
            roughness_layers: Default::default(),
            layer_tiles: 4,
        })
    }

    pub fn flat(width: usize, depth: usize, spacing: f32, height: f32) -> Result<Self, String> {
        if !(2..=MAX_TERRAIN_SIDE).contains(&width) || !(2..=MAX_TERRAIN_SIDE).contains(&depth) {
            return Err("Invalid heightfield dimensions".into());
        }
        Self::new(width, depth, spacing, vec![height; width * depth])
    }

    pub fn dimensions(&self) -> (usize, usize, f32) {
        (self.width, self.depth, self.spacing)
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn paint_weights(&self) -> Option<&[[u8; 4]]> {
        self.paint.as_deref()
    }

    /// Replace the layer blend map with one normalized weight per grid vertex.
    pub fn set_paint_weights(&mut self, weights: Vec<[u8; 4]>) -> Result<(), String> {
        if weights.len() != self.width * self.depth
            || weights
                .iter()
                .any(|w| w.iter().map(|&v| u16::from(v)).sum::<u16>() != 255)
        {
            return Err("Invalid terrain paint weights".into());
        }
        self.paint = Some(weights.into());
        Ok(())
    }

    pub fn layer_texture(&self, layer: usize) -> Option<&Texture> {
        self.layers.get(layer)?.as_deref()
    }

    pub fn normal_layer(&self, layer: usize) -> Option<&Texture> {
        self.normal_layers.get(layer)?.as_deref()
    }

    pub fn roughness_layer(&self, layer: usize) -> Option<&Texture> {
        self.roughness_layers.get(layer)?.as_deref()
    }

    pub(crate) fn has_layer_maps(&self) -> bool {
        self.layers
            .iter()
            .chain(&self.normal_layers)
            .chain(&self.roughness_layers)
            .any(Option::is_some)
    }

    fn set_map_slot(
        slots: &mut [Option<Arc<Texture>>; 4],
        layer: usize,
        texture: Option<Texture>,
    ) -> Result<(), String> {
        if layer >= 4
            || texture
                .as_ref()
                .is_some_and(|t| t.width() > layers::MAX_SIDE || t.height() > layers::MAX_SIDE)
        {
            return Err("Terrain maps require a valid slot and an image up to 256 by 256".into());
        }
        slots[layer] = texture.map(Arc::new);
        Ok(())
    }

    /// Set a linear tangent-space RGB normal map for a painted layer.
    pub fn set_normal_layer(
        &mut self,
        layer: usize,
        texture: Option<Texture>,
    ) -> Result<(), String> {
        Self::set_map_slot(&mut self.normal_layers, layer, texture)?;
        if !self.has_layer_maps() {
            self.layer_tiles = 4;
        }
        Ok(())
    }

    /// Set a linear roughness map whose red channel contains roughness.
    pub fn set_roughness_layer(
        &mut self,
        layer: usize,
        texture: Option<Texture>,
    ) -> Result<(), String> {
        Self::set_map_slot(&mut self.roughness_layers, layer, texture)?;
        if !self.has_layer_maps() {
            self.layer_tiles = 4;
        }
        Ok(())
    }

    pub fn layer_tiles(&self) -> u8 {
        self.layer_tiles
    }

    pub fn set_layer_tiles(&mut self, tiles: u8) -> Result<(), String> {
        if !(1..=16).contains(&tiles) || !self.has_layer_maps() {
            return Err("Import a layer image first and use a tiling value from 1 to 16".into());
        }
        self.layer_tiles = tiles;
        Ok(())
    }

    pub fn set_layer_texture(
        &mut self,
        layer: usize,
        texture: Option<Texture>,
    ) -> Result<(), String> {
        Self::set_map_slot(&mut self.layers, layer, texture)?;
        if !self.has_layer_maps() {
            self.layer_tiles = 4;
        }
        Ok(())
    }

    /// Blend one color layer into the grid. Weights always sum to 255.
    pub fn paint(
        &mut self,
        center: [f32; 2],
        radius: f32,
        strength: f32,
        layer: usize,
    ) -> Result<Option<[[usize; 2]; 2]>, String> {
        if layer >= 4
            || !center.iter().all(|v| v.is_finite())
            || !(0.01..=10000.).contains(&radius)
            || !(0.0..=1.).contains(&strength)
        {
            return Err("Invalid terrain paint brush".into());
        }
        let mut bounds: Option<[[usize; 2]; 2]> = None;
        let xs = local_brush_axis(self.width, self.spacing, center[0], radius);
        let zs = local_brush_axis(self.depth, self.spacing, center[1], radius);
        for z in zs {
            for x in xs.clone() {
                let p = self.grid_position(x, z);
                let distance = ((p[0] - center[0]).powi(2) + (p[2] - center[1]).powi(2)).sqrt();
                if distance >= radius {
                    continue;
                }
                let t = 1. - distance / radius;
                let alpha = t * t * (3. - 2. * t) * strength;
                let index = z * self.width + x;
                let old = terrain_weight(self.paint.as_deref(), index);
                let next = blend_paint_weights(old, layer, alpha);
                if next == old {
                    continue;
                }
                let count = self.width * self.depth;
                let weights = self
                    .paint
                    .get_or_insert_with(|| vec![DEFAULT_TERRAIN_WEIGHTS; count].into());
                Arc::make_mut(weights)[index] = next;
                let b = bounds.get_or_insert([[x, z], [x, z]]);
                b[0][0] = b[0][0].min(x);
                b[0][1] = b[0][1].min(z);
                b[1][0] = b[1][0].max(x);
                b[1][1] = b[1][1].max(z);
            }
        }
        Ok(bounds)
    }

    /// Export a 16-bit binary PGM. Comments preserve Gana spacing and height range.
    pub fn encode_pgm(&self) -> Vec<u8> {
        let min = self.heights.iter().copied().fold(f32::INFINITY, f32::min);
        let max = self
            .heights
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        let max = if max == min { min + 1. } else { max };
        let mut out = format!(
            "P5\n# gana-spacing {}\n# gana-height-range {min} {max}\n{} {}\n65535\n",
            self.spacing, self.width, self.depth
        )
        .into_bytes();
        for &height in self.heights.iter() {
            let value = (((height - min) / (max - min)).clamp(0., 1.) * 65535.).round() as u16;
            out.extend_from_slice(&value.to_be_bytes());
        }
        out
    }

    /// Read binary PGM with 8-bit or 16-bit samples. Files without Gana
    /// comments use one-unit spacing and a height range of 0 to 100.
    pub fn decode_pgm(bytes: &[u8]) -> Result<Self, String> {
        TiledHeightmap::decode(bytes)?.single_field()
    }

    /// X and Z are centered on the local origin.
    pub fn grid_position(&self, x: usize, z: usize) -> [f32; 3] {
        [
            (x as f32 - (self.width - 1) as f32 * 0.5) * self.spacing,
            self.heights[z * self.width + x],
            (z as f32 - (self.depth - 1) as f32 * 0.5) * self.spacing,
        ]
    }

    pub fn sample(&self, x: f32, z: f32) -> Option<f32> {
        let gx = x / self.spacing + (self.width - 1) as f32 * 0.5;
        let gz = z / self.spacing + (self.depth - 1) as f32 * 0.5;
        if !(0.0..=(self.width - 1) as f32).contains(&gx)
            || !(0.0..=(self.depth - 1) as f32).contains(&gz)
        {
            return None;
        }
        let ix = (gx.floor() as usize).min(self.width - 2);
        let iz = (gz.floor() as usize).min(self.depth - 2);
        let tx = gx - ix as f32;
        let tz = gz - iz as f32;
        let h = |dx, dz| self.heights[(iz + dz) * self.width + ix + dx];
        let a = h(0, 0) * (1. - tx) + h(1, 0) * tx;
        let b = h(0, 1) * (1. - tx) + h(1, 1) * tx;
        Some(a * (1. - tz) + b * tz)
    }

    /// Sample the exact rendered triangle and its local-space face normal.
    pub fn surface_at(&self, x: f32, z: f32) -> Option<(f32, [f32; 3])> {
        let gx = x / self.spacing + (self.width - 1) as f32 * 0.5;
        let gz = z / self.spacing + (self.depth - 1) as f32 * 0.5;
        if !(0.0..=(self.width - 1) as f32).contains(&gx)
            || !(0.0..=(self.depth - 1) as f32).contains(&gz)
        {
            return None;
        }
        let ix = (gx as usize).min(self.width - 2);
        let iz = (gz as usize).min(self.depth - 2);
        let tx = gx - ix as f32;
        let tz = gz - iz as f32;
        let a = self.heights[iz * self.width + ix];
        let b = self.heights[iz * self.width + ix + 1];
        let c = self.heights[(iz + 1) * self.width + ix];
        let d = self.heights[(iz + 1) * self.width + ix + 1];
        let (height, dx, dz) = if tx + tz <= 1. {
            (a + (b - a) * tx + (c - a) * tz, b - a, c - a)
        } else {
            (d + (c - d) * (1. - tx) + (b - d) * (1. - tz), d - c, d - b)
        };
        let normal = [-dx / self.spacing, 1., -dz / self.spacing];
        let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
        Some((height, normal.map(|v| v / length)))
    }

    /// Apply a radial brush in local coordinates. Returns the changed grid bounds.
    pub fn sculpt(
        &mut self,
        center: [f32; 2],
        brush: Brush,
    ) -> Result<Option<[[usize; 2]; 2]>, String> {
        if !center.iter().all(|v| v.is_finite())
            || !(0.01..=10000.).contains(&brush.radius)
            || !(0.0..=1000.).contains(&brush.strength)
            || (matches!(brush.mode, BrushMode::Smooth | BrushMode::Flatten) && brush.strength > 1.)
        {
            return Err("Invalid terrain brush".into());
        }
        let target = if brush.mode == BrushMode::Flatten {
            self.sample(center[0], center[1])
                .ok_or("Flatten center is outside terrain")?
        } else {
            0.
        };
        let original = (brush.mode == BrushMode::Smooth).then(|| Arc::clone(&self.heights));
        let mut bounds: Option<[[usize; 2]; 2]> = None;
        let width = self.width;
        let depth = self.depth;
        let spacing = self.spacing;
        let xs = local_brush_axis(width, spacing, center[0], brush.radius);
        let zs = local_brush_axis(depth, spacing, center[1], brush.radius);
        for z in zs {
            for x in xs.clone() {
                let px = (x as f32 - (width - 1) as f32 * 0.5) * spacing;
                let pz = (z as f32 - (depth - 1) as f32 * 0.5) * spacing;
                let distance = ((px - center[0]).powi(2) + (pz - center[1]).powi(2)).sqrt();
                if distance >= brush.radius {
                    continue;
                }
                let t = 1. - distance / brush.radius;
                let weight = t * t * (3. - 2. * t) * brush.strength;
                let index = z * width + x;
                let old = self.heights[index];
                let value = match brush.mode {
                    BrushMode::Raise => old + weight,
                    BrushMode::Lower => old - weight,
                    BrushMode::Flatten => old + (target - old) * weight,
                    BrushMode::Smooth => {
                        let mut sum = 0.;
                        let mut count = 0.;
                        for nz in z.saturating_sub(1)..=(z + 1).min(depth - 1) {
                            for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                                sum += original.as_ref().unwrap()[nz * width + nx];
                                count += 1.;
                            }
                        }
                        old + (sum / count - old) * weight
                    }
                }
                .clamp(-10000., 10000.);
                if value == old {
                    continue;
                }
                Arc::make_mut(&mut self.heights)[index] = value;
                let b = bounds.get_or_insert([[x, z], [x, z]]);
                b[0][0] = b[0][0].min(x);
                b[0][1] = b[0][1].min(z);
                b[1][0] = b[1][0].max(x);
                b[1][1] = b[1][1].max(z);
            }
        }
        Ok(bounds)
    }

    fn grid_normal(&self, x: usize, z: usize) -> [f32; 3] {
        let lx = x.saturating_sub(1);
        let rx = (x + 1).min(self.width - 1);
        let bz = z.saturating_sub(1);
        let fz = (z + 1).min(self.depth - 1);
        let dx = (self.heights[z * self.width + rx] - self.heights[z * self.width + lx])
            / ((rx - lx) as f32 * self.spacing);
        let dz = (self.heights[fz * self.width + x] - self.heights[bz * self.width + x])
            / ((fz - bz) as f32 * self.spacing);
        let length = (dx * dx + 1. + dz * dz).sqrt();
        [-dx / length, 1. / length, -dz / length]
    }

    pub fn to_mesh(&self) -> Result<Mesh, String> {
        let mut vertices = Vec::with_capacity(self.width * self.depth);
        let mut normals = Vec::with_capacity(self.width * self.depth);
        for z in 0..self.depth {
            for x in 0..self.width {
                vertices.push(self.grid_position(x, z));
                normals.push(self.grid_normal(x, z));
            }
        }
        let mut triangles = Vec::with_capacity((self.width - 1) * (self.depth - 1) * 2);
        for z in 0..self.depth - 1 {
            for x in 0..self.width - 1 {
                let a = (z * self.width + x) as u32;
                let c = a + self.width as u32;
                triangles.extend([[a, c, a + 1], [a + 1, c, c + 1]]);
            }
        }
        let mesh = Mesh::new_with_vertex_normals(vertices, triangles, normals)?
            .with_terrain_grid(self.height_snapshot());
        self.apply_mesh_surface(mesh, None)
    }

    /// Reuse a verified canonical grid when only paint or layer data changed.
    /// Fall back to a full build for externally supplied or stale geometry.
    pub(crate) fn refresh_surface_mesh(
        &self,
        previous: &Self,
        mesh: &Mesh,
    ) -> Result<Mesh, String> {
        if !previous.height_snapshot().matches_field(self)
            || mesh.vertices().len() != self.width * self.depth
            || mesh.vertex_normals().len() != self.width * self.depth
            || mesh.triangles().len() != (self.width - 1) * (self.depth - 1) * 2
        {
            return self.to_mesh();
        }
        if mesh.matches_terrain_grid(self) {
            return self.apply_mesh_surface(mesh.geometry_only(), Some(mesh));
        }
        for z in 0..self.depth {
            for x in 0..self.width {
                let i = z * self.width + x;
                if mesh.vertices()[i].map(f32::to_bits)
                    != self.grid_position(x, z).map(f32::to_bits)
                    || mesh.vertex_normals()[i].map(f32::to_bits)
                        != self.grid_normal(x, z).map(f32::to_bits)
                {
                    return self.to_mesh();
                }
            }
        }
        for (cell, pair) in mesh.triangles().as_chunks::<2>().0.iter().enumerate() {
            let x = cell % (self.width - 1);
            let z = cell / (self.width - 1);
            let a = (z * self.width + x) as u32;
            let c = a + self.width as u32;
            if *pair != [[a, c, a + 1], [a + 1, c, c + 1]] {
                return self.to_mesh();
            }
        }
        self.apply_mesh_surface(
            mesh.geometry_only()
                .with_terrain_grid(self.height_snapshot()),
            None,
        )
    }

    fn apply_mesh_surface(&self, mesh: Mesh, source: Option<&Mesh>) -> Result<Mesh, String> {
        let surface = TerrainSurface::new(self)?;
        if surface.materials.is_empty() {
            return Ok(mesh);
        }
        let layered = self.has_layer_maps();
        let mesh = mesh.with_terrain_material(surface.materials, self, source)?;
        let mesh = if let Some(source) = source.filter(|m| m.can_reuse_terrain_uv(self, layered)) {
            mesh.reuse_terrain_uv(
                source,
                self,
                layered,
                surface.textures,
                surface.material_textures,
            )?
        } else {
            let mut uv = Vec::with_capacity(self.width * self.depth);
            for z in 0..self.depth {
                for x in 0..self.width {
                    uv.push(if layered {
                        [
                            (x as f32 * 255. / (self.width - 1) as f32 + 0.5) / 256.,
                            (z as f32 * 255. / (self.depth - 1) as f32 + 0.5) / 256.,
                        ]
                    } else {
                        [
                            (x as f32 + 0.5) / self.width as f32,
                            (z as f32 + 0.5) / self.depth as f32,
                        ]
                    });
                }
            }
            mesh.with_textures(uv, surface.textures, surface.material_textures)?
                .with_terrain_uv_layout(layered)
        };
        let mesh = if surface.normal_textures.is_empty() {
            mesh
        } else {
            mesh.with_normal_textures(surface.normal_textures)?
        };
        if surface.metallic_roughness_textures.is_empty() {
            Ok(mesh)
        } else {
            mesh.with_metallic_roughness_textures(surface.metallic_roughness_textures)
        }
    }
    /// Intersect a local-space ray with the same triangles used for rendering.
    pub fn raycast(&self, origin: [f32; 3], direction: [f32; 3]) -> Option<[f32; 3]> {
        fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
            std::array::from_fn(|i| a[i] - b[i])
        }
        fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
            (0..3).map(|i| a[i] * b[i]).sum()
        }
        fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        }
        if !origin.iter().chain(&direction).all(|v| v.is_finite()) {
            return None;
        }
        // Clip the ray to the XZ grid, then visit only cells crossed by it.
        let mins = [
            -((self.width - 1) as f64) * f64::from(self.spacing) * 0.5,
            -((self.depth - 1) as f64) * f64::from(self.spacing) * 0.5,
        ];
        let sizes = [self.width - 1, self.depth - 1];
        let axes = [0, 2];
        let mut enter = 0.0_f64;
        let mut exit = f64::INFINITY;
        for i in 0..2 {
            let o = f64::from(origin[axes[i]]);
            let d = f64::from(direction[axes[i]]);
            let max = mins[i] + sizes[i] as f64 * f64::from(self.spacing);
            if d == 0. {
                if o < mins[i] || o > max {
                    return None;
                }
            } else {
                let a = (mins[i] - o) / d;
                let b = (max - o) / d;
                enter = enter.max(a.min(b));
                exit = exit.min(a.max(b));
            }
        }
        if enter > exit {
            return None;
        }
        let spacing = f64::from(self.spacing);
        let mut cell: [isize; 2] = std::array::from_fn(|i| {
            let coordinate = (f64::from(origin[axes[i]]) + enter * f64::from(direction[axes[i]])
                - mins[i])
                / spacing;
            (coordinate.floor() as isize).clamp(0, sizes[i] as isize - 1)
        });
        let step: [isize; 2] = std::array::from_fn(|i| {
            let d = direction[axes[i]];
            if d > 0. {
                1
            } else if d < 0. {
                -1
            } else {
                0
            }
        });
        let boundary_time = |i: usize, c: isize| {
            if step[i] == 0 {
                return f64::INFINITY;
            }
            let boundary = c + isize::from(step[i] > 0);
            (mins[i] + boundary as f64 * spacing - f64::from(origin[axes[i]]))
                / f64::from(direction[axes[i]])
        };
        let mut nearest = f32::INFINITY;
        while (0..2).all(|i| cell[i] >= 0 && cell[i] < sizes[i] as isize) {
            let x = cell[0] as usize;
            let z = cell[1] as usize;
            let a = self.grid_position(x, z);
            let b = self.grid_position(x + 1, z);
            let c = self.grid_position(x, z + 1);
            let d = self.grid_position(x + 1, z + 1);
            for [v0, v1, v2] in [[a, c, b], [b, c, d]] {
                let e1 = sub(v1, v0);
                let e2 = sub(v2, v0);
                let p = cross(direction, e2);
                let det = dot(e1, p);
                if det.abs() < 1e-8 {
                    continue;
                }
                let s = sub(origin, v0);
                let u = dot(s, p) / det;
                let q = cross(s, e1);
                let v = dot(direction, q) / det;
                let t = dot(e2, q) / det;
                if u >= 0. && v >= 0. && u + v <= 1. && t >= 0. && t < nearest {
                    nearest = t;
                }
            }
            let times = [boundary_time(0, cell[0]), boundary_time(1, cell[1])];
            let next = times[0].min(times[1]);
            if f64::from(nearest) <= next || next > exit || !next.is_finite() {
                break;
            }
            for i in 0..2 {
                if times[i] <= next {
                    cell[i] += step[i];
                }
            }
        }
        nearest
            .is_finite()
            .then(|| std::array::from_fn(|i| origin[i] + direction[i] * nearest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_refresh_shares_only_matching_terrain_uv_layouts() {
        let mut field = HeightField::flat(17, 13, 0.75, 2.).unwrap();
        field
            .set_layer_texture(0, Some(Texture::new(2, 2, vec![100; 16]).unwrap()))
            .unwrap();
        let original = field.to_mesh().unwrap();
        let mut painted = field.clone();
        painted.paint([0., 0.], 2., 0.9, 1).unwrap();
        let refreshed = painted.refresh_surface_mesh(&field, &original).unwrap();
        assert_eq!(refreshed, painted.to_mesh().unwrap());
        assert_eq!(
            refreshed.texcoords().as_ptr(),
            original.texcoords().as_ptr()
        );
        assert_eq!(
            refreshed.triangle_materials().as_ptr(),
            original.triangle_materials().as_ptr()
        );
        let mut unlayered = painted.clone();
        unlayered.set_layer_texture(0, None).unwrap();
        let unlayered_mesh = unlayered
            .refresh_surface_mesh(&painted, &refreshed)
            .unwrap();
        assert_eq!(unlayered_mesh, unlayered.to_mesh().unwrap());
        assert_ne!(
            unlayered_mesh.texcoords().as_ptr(),
            original.texcoords().as_ptr()
        );
        let replaced = original
            .clone()
            .with_textures(
                vec![[0.; 2]; original.vertices().len()],
                original.textures().to_vec(),
                original.material_textures().to_vec(),
            )
            .unwrap();
        assert!(!replaced.can_reuse_terrain_uv(&field, true));
        assert_eq!(
            painted.refresh_surface_mesh(&field, &replaced).unwrap(),
            painted.to_mesh().unwrap()
        );
    }

    #[test]
    fn surface_refresh_matches_full_build_and_rejects_stale_geometry() {
        let mut previous = HeightField::flat(17, 13, 0.75, 2.).unwrap();
        previous
            .sculpt(
                [1., -1.],
                Brush {
                    mode: BrushMode::Raise,
                    radius: 3.,
                    strength: 2.,
                },
            )
            .unwrap();
        let original = previous.to_mesh().unwrap();
        assert!(original.matches_terrain_grid(&previous));
        let without_provenance = original
            .clone()
            .with_vertex_normals(original.vertex_normals().to_vec())
            .unwrap();
        assert!(!without_provenance.matches_terrain_grid(&previous));
        assert_eq!(original, without_provenance);
        let mut painted = previous.clone();
        painted
            .set_layer_texture(2, Some(Texture::new(2, 2, vec![100; 16]).unwrap()))
            .unwrap();
        painted.paint([0., 0.], 2., 0.9, 2).unwrap();
        let refreshed = painted.refresh_surface_mesh(&previous, &original).unwrap();
        let rebuilt = painted.to_mesh().unwrap();
        assert_eq!(refreshed, rebuilt);
        assert_eq!(refreshed.content_id(), rebuilt.content_id());
        let validated = painted
            .refresh_surface_mesh(&previous, &without_provenance)
            .unwrap();
        assert_eq!(validated, rebuilt);
        assert!(validated.matches_terrain_grid(&painted));

        let mut stale = original.vertices().to_vec();
        stale[0][1] += 1.;
        let external = Mesh::new_with_vertex_normals(
            stale,
            original.triangles().to_vec(),
            original.vertex_normals().to_vec(),
        )
        .unwrap();
        assert_eq!(
            painted.refresh_surface_mesh(&previous, &external).unwrap(),
            rebuilt
        );
        let wrong_normals = Mesh::new_with_vertex_normals(
            original.vertices().to_vec(),
            original.triangles().to_vec(),
            vec![[0., 0., 1.]; original.vertices().len()],
        )
        .unwrap();
        assert_eq!(
            painted
                .refresh_surface_mesh(&previous, &wrong_normals)
                .unwrap(),
            rebuilt
        );

        painted
            .sculpt(
                [0., 0.],
                Brush {
                    mode: BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        assert_eq!(
            painted.refresh_surface_mesh(&previous, &original).unwrap(),
            painted.to_mesh().unwrap()
        );
    }

    #[test]
    #[ignore = "manual terrain surface refresh timing"]
    fn benchmark_terrain_surface_refresh() {
        use std::{hint::black_box, time::Instant};
        let previous = HeightField::flat(257, 257, 1., 0.).unwrap();
        let original = previous.to_mesh().unwrap();
        let mut painted = previous.clone();
        painted.paint([0., 0.], 4., 1., 1).unwrap();
        let start = Instant::now();
        let rebuilt = black_box(painted.to_mesh().unwrap());
        let full = start.elapsed();
        let start = Instant::now();
        let refreshed = black_box(painted.refresh_surface_mesh(&previous, &original).unwrap());
        let reuse = start.elapsed();
        assert_eq!(rebuilt, refreshed);
        eprintln!(
            "257 by 257 grid, debug: full build {full:?}, verified surface refresh {reuse:?}"
        );
    }

    #[test]
    #[ignore = "manual small-brush traversal timing"]
    fn benchmark_small_brush_traversal() {
        use std::{hint::black_box, time::Instant};
        let mut field = HeightField::flat(257, 257, 1., 0.).unwrap();
        let brush = Brush {
            mode: BrushMode::Raise,
            radius: 2.5,
            strength: 0.,
        };
        let start = Instant::now();
        for _ in 0..200 {
            let mut candidates = 0;
            for z in 0..field.depth {
                for x in 0..field.width {
                    let p = field.grid_position(x, z);
                    if (p[0].powi(2) + p[2].powi(2)).sqrt() < brush.radius {
                        candidates += 1;
                    }
                }
            }
            black_box(candidates);
        }
        let full = start.elapsed();
        let start = Instant::now();
        for _ in 0..200 {
            black_box(field.sculpt([0., 0.], brush).unwrap());
        }
        eprintln!(
            "200 small brushes: full distance scan {full:?}, bounded no-op sculpt {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn bounded_brushes_match_full_grid_reference() {
        let mut source = HeightField::flat(37, 29, 0.13, 0.).unwrap();
        source.heights = (0..37 * 29)
            .map(|i| ((i * 31) % 97) as f32 * 0.05)
            .collect::<Vec<_>>()
            .into();
        for center in [[0., 0.], [-2.3, -1.8], [2.2, 1.7], [20., -20.]] {
            for radius in [0.01, 0.13, 0.7, 10.] {
                for mode in [
                    BrushMode::Raise,
                    BrushMode::Lower,
                    BrushMode::Smooth,
                    BrushMode::Flatten,
                ] {
                    let mut field = source.clone();
                    let brush = Brush {
                        mode,
                        radius,
                        strength: 0.7,
                    };
                    let target = source.sample(center[0], center[1]);
                    if mode == BrushMode::Flatten && target.is_none() {
                        assert!(field.sculpt(center, brush).is_err());
                        continue;
                    }
                    let mut expected = source.heights.to_vec();
                    for z in 0..source.depth {
                        for x in 0..source.width {
                            let p = source.grid_position(x, z);
                            let distance =
                                ((p[0] - center[0]).powi(2) + (p[2] - center[1]).powi(2)).sqrt();
                            if distance >= radius {
                                continue;
                            }
                            let t = 1. - distance / radius;
                            let weight = t * t * (3. - 2. * t) * brush.strength;
                            let index = z * source.width + x;
                            let old = source.heights[index];
                            expected[index] = match mode {
                                BrushMode::Raise => old + weight,
                                BrushMode::Lower => old - weight,
                                BrushMode::Flatten => old + (target.unwrap() - old) * weight,
                                BrushMode::Smooth => {
                                    let mut sum = 0.;
                                    let mut count = 0.;
                                    for nz in z.saturating_sub(1)..=(z + 1).min(source.depth - 1) {
                                        for nx in
                                            x.saturating_sub(1)..=(x + 1).min(source.width - 1)
                                        {
                                            sum += source.heights[nz * source.width + nx];
                                            count += 1.;
                                        }
                                    }
                                    old + (sum / count - old) * weight
                                }
                            }
                            .clamp(-10000., 10000.);
                        }
                    }
                    field.sculpt(center, brush).unwrap();
                    assert_eq!(&*field.heights, expected.as_slice());
                }
                let mut field = source.clone();
                field.paint(center, radius, 0.8, 2).unwrap();
                for z in 0..source.depth {
                    for x in 0..source.width {
                        let p = source.grid_position(x, z);
                        let distance =
                            ((p[0] - center[0]).powi(2) + (p[2] - center[1]).powi(2)).sqrt();
                        let expected = if distance < radius {
                            let t = 1. - distance / radius;
                            blend_paint_weights(
                                DEFAULT_TERRAIN_WEIGHTS,
                                2,
                                t * t * (3. - 2. * t) * 0.8,
                            )
                        } else {
                            DEFAULT_TERRAIN_WEIGHTS
                        };
                        assert_eq!(
                            terrain_weight(field.paint.as_deref(), z * source.width + x),
                            expected
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_op_brushes_preserve_shared_storage() {
        let mut field = HeightField::flat(129, 129, 1., 0.).unwrap();
        let snapshot = field.height_snapshot();
        let brush = Brush {
            mode: BrushMode::Raise,
            radius: 1.,
            strength: 0.,
        };
        assert!(field.sculpt([0., 0.], brush).unwrap().is_none());
        assert!(snapshot.matches_field(&field));
        assert!(field.paint([1000., 1000.], 1., 1., 1).unwrap().is_none());
        assert!(field.paint.is_none());
    }

    #[test]
    fn height_snapshots_ignore_paint_without_retaining_it() {
        let mut field = HeightField::flat(9, 9, 1., 0.).unwrap();
        field.paint([0., 0.], 2., 1., 1).unwrap();
        let count = Arc::strong_count(field.paint.as_ref().unwrap());
        let snapshot = field.height_snapshot();
        assert_eq!(Arc::strong_count(field.paint.as_ref().unwrap()), count);
        assert!(snapshot.matches_field(&field));
        field.paint([0., 0.], 2., 1., 2).unwrap();
        assert!(snapshot.matches_field(&field));
        field
            .sculpt(
                [0., 0.],
                Brush {
                    mode: BrushMode::Raise,
                    radius: 2.,
                    strength: 1.,
                },
            )
            .unwrap();
        assert!(!snapshot.matches_field(&field));
        assert!(snapshot.heights().iter().all(|&h| h == 0.));
    }

    #[test]
    fn standalone_terrain_documents_round_trip_and_validate_identity() {
        let mut field = HeightField::flat(17, 17, 1., 3.).unwrap();
        field.paint([0., 0.], 3., 0.5, 1).unwrap();
        let terrain = TerrainAsset {
            mesh: field.to_mesh().unwrap().content_id(),
            field,
        };
        let text = terrain.encode_document().unwrap();
        assert_eq!(TerrainAsset::decode_document(&text).unwrap(), terrain);
        assert!(TerrainAsset::decode_document(
            &text.replace(&format!("terrain {} ", terrain.mesh), "terrain 0 ")
        )
        .is_err());
        assert!(TerrainAsset::decode_document(&(text.clone() + "extra\n")).is_err());
        assert!(TerrainAsset::decode_document("gana-terrain 2\n").is_err());
        let invalid = TerrainAsset {
            mesh: 0,
            ..terrain.clone()
        };
        assert!(invalid.encode_document().is_err());
        assert!(
            TerrainAsset::decode_document(&"x".repeat(TerrainAsset::MAX_DOCUMENT_BYTES + 1))
                .is_err()
        );

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gana-terrain-{}-{nonce}.gana-terrain",
            std::process::id()
        ));
        terrain.save_document(&path).unwrap();
        assert_eq!(TerrainAsset::load_document(&path).unwrap(), terrain);
        let mut scene = Scene::default();
        let id = scene
            .add_terrain_asset("Ground".into(), terrain.clone())
            .unwrap();
        assert_eq!(id, terrain.mesh);
        assert_eq!(scene.terrain(id), Some(&terrain.field));
        scene
            .add_terrain_asset("Ground".into(), terrain.clone())
            .unwrap();
        assert_eq!(scene.terrains.len(), 1);
        let original = scene.clone();
        assert!(scene.add_terrain_asset("Invalid".into(), invalid).is_err());
        assert_eq!(scene, original);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn terrain_runs_are_lossless_bounded_and_only_used_when_smaller() {
        let mut field = HeightField::flat(33, 33, 1., 4.).unwrap();
        field.paint([0., 0.], 2., 1., 1).unwrap();
        let terrain = TerrainAsset { mesh: 1, field };
        let mut record = String::new();
        let [heights, _, _] = terrain.encode_measured(&mut record).unwrap();
        assert!(record.contains(" rle "));
        assert!(record.contains(" paint-rle "));
        assert!(heights < 33 * 33 * 8);
        assert_eq!(TerrainAsset::decode(&record).unwrap(), terrain);
        let bits = [0u32, (-0.0f32).to_bits(), 1, 2];
        assert!(encode_runs(bits, bits.len(), 4).is_none());
        assert!(decode_runs("0000000000000000", 1).is_err());
        assert!(decode_runs("ffffffff00000000", 4).is_err());
        assert!(decode_runs("0000000100000000", 2).is_err());
        assert!(decode_runs("00000001zzzzzzzz", 1).is_err());
        assert_eq!(
            decode_runs("00000002000000000000000180000000", 3).unwrap(),
            vec![0, 0, (-0.0f32).to_bits()]
        );
    }

    #[test]
    fn vegetation_scatter_uses_cached_terrain_and_density_mask() {
        let field = HeightField::flat(33, 33, 1., 4.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(crate::SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: crate::Transform::default(),
        });
        let index = scene.terrain_surface_index().unwrap();
        let ray = [2., 20., 2.];
        assert_eq!(
            index.raycast(ray, [0., -1., 0.], 30., None).unwrap(),
            scene
                .terrain_raycast(ray, [0., -1., 0.], 30., None)
                .unwrap()
        );
        let placements = index
            .scatter(
                crate::VegetationSettings {
                    spacing: 2.,
                    density: 1.,
                    max_slope_degrees: 30.,
                    seed: 7,
                },
                crate::VegetationRegion {
                    min: [-4, -4],
                    max: [4, 4],
                },
                &[crate::VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [1., 1.],
                }],
                20.,
                -10.,
                |x, _| if x < 0. { 1. } else { 0. },
            )
            .unwrap();
        assert!(!placements.is_empty());
        assert!(placements
            .iter()
            .all(|p| p.position[0] < 0. && (p.position[1] - 4.).abs() < 0.0001));
        assert!(index
            .scatter(
                crate::VegetationSettings {
                    spacing: 2.,
                    density: 1.,
                    max_slope_degrees: 30.,
                    seed: 7
                },
                crate::VegetationRegion {
                    min: [0, 0],
                    max: [1, 1]
                },
                &[crate::VegetationSpecies {
                    id: 1,
                    weight: 1.,
                    scale: [1., 1.]
                }],
                -10.,
                20.,
                |_, _| 1.,
            )
            .is_err());
    }

    #[test]
    fn terrain_world_hits_follow_triangles_and_transforms() {
        let field = HeightField::new(2, 2, 2., vec![0., 0., 0., 4.]).unwrap();
        let (height, normal) = field.surface_at(0.5, 0.5).unwrap();
        assert_eq!(height, 2.);
        assert!(normal[1] > 0. && normal[0] < 0. && normal[2] < 0.);
        assert_ne!(field.sample(0.5, 0.5).unwrap(), height);
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(crate::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        for (id, y) in [(1, 0.), (2, 10.)] {
            scene.objects.push(crate::SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: "Terrain".into(),
                transform: crate::Transform {
                    position: [3., y, -2.],
                    scale: [2., 3., 2.],
                    ..Default::default()
                },
            });
        }
        let hit = scene
            .terrain_raycast([4., 30., -1.], [0., -2., 0.], 50., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 2);
        assert!((hit.position[1] - 16.).abs() < 0.0001);
        assert!((hit.distance - 14.).abs() < 0.0001);
        let lower = scene
            .terrain_raycast([4., 30., -1.], [0., -1., 0.], 50., Some(2))
            .unwrap()
            .unwrap();
        assert_eq!(lower.object, 1);
        assert!(scene
            .terrain_raycast([4., 30., -1.], [0., -1., 0.], 10., None)
            .unwrap()
            .is_none());
        assert!(scene.terrain_raycast([0.; 3], [0.; 3], 1., None).is_err());
    }

    fn brush(mode: BrushMode, strength: f32) -> Brush {
        Brush {
            mode,
            radius: 2.,
            strength,
        }
    }

    #[test]
    fn samples_grid_and_builds_upward_mesh() {
        let field = HeightField::new(2, 2, 2., vec![0., 2., 4., 6.]).unwrap();
        assert_eq!(field.sample(0., 0.), Some(3.));
        assert_eq!(field.sample(1., 1.), Some(6.));
        assert_eq!(field.sample(1.01, 0.), None);
        assert_eq!(field.sample(f32::NAN, 0.), None);
        let mesh = field.to_mesh().unwrap();
        assert_eq!(mesh.triangles(), &[[0, 2, 1], [1, 2, 3]]);
        assert!(mesh.vertex_normals().iter().all(|n| n[1] > 0.));
        assert_eq!(
            field.raycast([0., 10., 0.], [0., -1., 0.]),
            Some([0., 3., 0.])
        );
        assert!(field.raycast([5., 10., 0.], [0., -1., 0.]).is_none());
        assert_eq!(
            field.raycast([-3., 9., -3.], [1., -1., 1.]),
            Some([0.75, 5.25, 0.75])
        );
        assert!(field.raycast([3., 10., 0.], [1., -1., 0.]).is_none());
    }

    #[test]
    fn binary_heightmaps_round_trip_and_validate_pixels() {
        let field = HeightField::new(2, 2, 2.5, vec![-4., 0., 3., 8.]).unwrap();
        let decoded = HeightField::decode_pgm(&field.encode_pgm()).unwrap();
        assert_eq!(decoded.dimensions(), field.dimensions());
        for (a, b) in decoded.heights().iter().zip(field.heights()) {
            assert!((a - b).abs() < 0.0002);
        }
        let mut external = b"P5\n2 2\n255\n".to_vec();
        external.extend_from_slice(&[10, 32, 0, 255]);
        assert_eq!(
            HeightField::decode_pgm(&external).unwrap().heights()[3],
            100.
        );
        external.pop();
        assert!(HeightField::decode_pgm(&external).is_err());
        assert!(HeightField::decode_pgm(b"P5\n999999999 2\n255\n").is_err());
    }

    #[test]
    fn brushes_change_only_their_radius_and_preserve_snapshots() {
        let original = HeightField::flat(7, 7, 1., 0.).unwrap();
        let mut field = original.clone();
        let bounds = field
            .sculpt([0., 0.], brush(BrushMode::Raise, 2.))
            .unwrap()
            .unwrap();
        assert_eq!(bounds, [[2, 2], [4, 4]]);
        assert_eq!(field.sample(0., 0.), Some(2.));
        assert_eq!(original.sample(0., 0.), Some(0.));
        field.sculpt([0., 0.], brush(BrushMode::Lower, 2.)).unwrap();
        assert_eq!(field.sample(0., 0.), Some(0.));
        let before = field.clone();
        assert!(field
            .sculpt([0., 0.], brush(BrushMode::Smooth, 2.))
            .is_err());
        assert_eq!(field, before);
    }

    #[test]
    fn smoothing_and_flattening_use_original_heights() {
        let mut field = HeightField::flat(5, 5, 1., 0.).unwrap();
        field.sculpt([0., 0.], brush(BrushMode::Raise, 9.)).unwrap();
        field
            .sculpt([0., 0.], brush(BrushMode::Smooth, 1.))
            .unwrap();
        assert!(field.sample(0., 0.).unwrap() < 9.);
        let target = field.sample(1., 0.).unwrap();
        field
            .sculpt([1., 0.], brush(BrushMode::Flatten, 1.))
            .unwrap();
        assert_eq!(field.sample(1., 0.), Some(target));
        assert!(field
            .sculpt([99., 0.], brush(BrushMode::Flatten, 1.))
            .is_err());
    }

    #[test]
    fn paint_blends_normalized_layers_and_round_trips() {
        let mut field = HeightField::flat(7, 7, 1., 0.).unwrap();
        let original = field.clone();
        assert_eq!(field.paint([0., 0.], 2., 0., 1).unwrap(), None);
        assert!(field.paint([0., 0.], 2., 1., 4).is_err());
        assert!(field.paint([f32::NAN, 0.], 2., 1., 1).is_err());
        assert_eq!(field, original);
        assert_eq!(
            field.paint([0., 0.], 2., 0.5, 1).unwrap(),
            Some([[2, 2], [4, 4]])
        );
        field.paint([0., 0.], 2., 0.5, 2).unwrap();
        let weights = field.paint_weights().unwrap();
        assert!(weights
            .iter()
            .all(|p| p.iter().map(|&v| u16::from(v)).sum::<u16>() == 255));
        assert_eq!(weights[0], [255, 0, 0, 0]);
        assert!(weights[24][0] > 0 && weights[24][1] > 0 && weights[24][2] > 0);
        let painted = field.clone();
        field.sculpt([0., 0.], brush(BrushMode::Raise, 1.)).unwrap();
        assert_eq!(field.paint_weights(), painted.paint_weights());
        let asset = crate::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap();
        assert_eq!(asset.mesh.textures().len(), 2);
        assert_eq!(asset.mesh.material_textures(), &[Some(0)]);
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset).unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert_eq!(crate::scene_io::decode(&encoded).unwrap(), scene);
        let record = format!(
            "terrain 1 2 2 1 {} paint {}",
            "00000000".repeat(4),
            "00000000".repeat(4)
        );
        assert!(TerrainAsset::decode(&record).is_err());
    }

    #[test]
    fn layer_images_tile_and_survive_scene_round_trip() {
        let mut field = HeightField::flat(7, 7, 1., 0.).unwrap();
        let image = Texture::new(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        field.set_layer_texture(1, Some(image.clone())).unwrap();
        assert_eq!(field.layer_tiles(), 4);
        assert!(field.set_layer_tiles(0).is_err());
        assert!(field.set_layer_tiles(17).is_err());
        let default_tiles = field.to_mesh().unwrap().content_id();
        field.set_layer_tiles(2).unwrap();
        assert_ne!(field.to_mesh().unwrap().content_id(), default_tiles);
        field.paint([0., 0.], 3., 1., 1).unwrap();
        let mesh = field.to_mesh().unwrap();
        let baked = &mesh.textures()[0];
        assert_eq!((baked.width(), baked.height()), (256, 256));
        assert!(baked
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| i16::from(p[0]) - i16::from(p[2]) > 20));
        assert!(baked
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| i16::from(p[2]) - i16::from(p[0]) > 20));
        let asset = crate::MeshAsset::new("Terrain".into(), mesh).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset).unwrap();
        scene.terrains.push(TerrainAsset {
            mesh,
            field: field.clone(),
        });
        let saved = crate::scene_io::encode(&scene).unwrap();
        assert_eq!(crate::scene_io::decode(&saved).unwrap(), scene);
        assert_eq!(field.layer_texture(1), Some(&image));
        assert_eq!(field.layer_tiles(), 2);
        assert!(field.set_layer_texture(4, Some(image)).is_err());
        assert!(field
            .set_layer_texture(0, Some(Texture::new(257, 1, vec![0; 257 * 4]).unwrap()))
            .is_err());
        field.set_layer_texture(1, None).unwrap();
        assert!(field.layer_texture(1).is_none());
        assert_eq!(field.layer_tiles(), 4);
        assert!(field.set_layer_tiles(3).is_err());
        assert_ne!(field.to_mesh().unwrap().content_id(), mesh);
    }

    #[test]
    fn material_layers_blend_in_linear_space_and_round_trip() {
        let mut field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let normal = Texture::new(1, 1, vec![255, 128, 128, 255]).unwrap();
        let rough = Texture::new(1, 1, vec![32, 0, 0, 255]).unwrap();
        field.set_normal_layer(1, Some(normal.clone())).unwrap();
        field.set_roughness_layer(1, Some(rough.clone())).unwrap();
        field.set_layer_tiles(3).unwrap();
        let before = field.to_mesh().unwrap();
        field.paint([0., 0.], 2., 1., 1).unwrap();
        let mesh = field.to_mesh().unwrap();
        let normal_id = mesh.normal_textures()[0].unwrap().texture as usize;
        let rough_id = mesh.metallic_roughness_textures()[0].unwrap() as usize;
        assert_eq!(mesh.materials()[0].roughness, 1.);
        let center = (128 * 256 + 128) * 4;
        let n = &mesh.textures()[normal_id].pixels()[center..center + 4];
        let r = &mesh.textures()[rough_id].pixels()[center..center + 4];
        assert!(n[0] > 250 && n[2] < 132);
        assert_eq!([r[0], r[2], r[3]], [255, 0, 255]);
        assert!((32..=35).contains(&r[1]));
        assert_ne!(mesh.content_id(), before.content_id());
        let mut scene = Scene::default();
        let id = scene
            .add_asset(crate::MeshAsset::new("Terrain".into(), mesh).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset {
            mesh: id,
            field: field.clone(),
        });
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert_eq!(crate::scene_io::decode(&encoded).unwrap(), scene);
        assert_eq!(field.normal_layer(1), Some(&normal));
        assert_eq!(field.roughness_layer(1), Some(&rough));
        assert!(field.set_normal_layer(4, None).is_err());
        assert!(field
            .set_roughness_layer(0, Some(Texture::new(257, 1, vec![0; 257 * 4]).unwrap()))
            .is_err());
        field.set_normal_layer(1, None).unwrap();
        field.set_roughness_layer(1, None).unwrap();
        assert_eq!(field.layer_tiles(), 4);
        assert!(field.to_mesh().unwrap().normal_textures().is_empty());
    }

    #[test]
    fn rejects_invalid_fields_and_records() {
        assert!(HeightField::flat(usize::MAX, 2, 1., 0.).is_err());
        assert!(HeightField::flat(2, 2, f32::NAN, 0.).is_err());
        assert!(HeightField::flat(2, 2, 1., f32::INFINITY).is_err());
        assert!(TerrainAsset::decode("terrain 1 999999999 2 1 00").is_err());
        assert!(TerrainAsset::decode("terrain 1 2 2 1 7f800000000000000000000000000000").is_err());
    }

    #[test]
    fn terrain_scene_round_trips_and_rejects_mismatched_meshes() {
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let asset = crate::MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap();
        let mut scene = Scene::default();
        let mesh = scene.add_asset(asset).unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert_eq!(crate::scene_io::decode(&encoded).unwrap(), scene);
        scene.terrains[0]
            .field
            .sculpt([0., 0.], brush(BrushMode::Raise, 1.))
            .unwrap();
        assert!(crate::scene_io::encode(&scene).is_err());
    }
}
