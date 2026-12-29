//! Binary PGM decoding and seamless heightfield tiling.
use super::{HeightField, MAX_TERRAIN_SIDE};

const MAX_MAP_SIDE: usize = (MAX_TERRAIN_SIDE - 1) * 16 + 1;

/// A validated binary heightmap. Pixel storage is borrowed from the source.
pub struct TiledHeightmap<'a> {
    width: usize,
    depth: usize,
    spacing: f32,
    range: [f32; 2],
    max: u32,
    stride: usize,
    pixels: &'a [u8],
    float_samples: Option<&'a [f32]>,
    source_range: [f32; 2],
}

/// One centered local field and its placement in the centered source map.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainHeightTile {
    pub grid: [usize; 2],
    pub center: [f32; 3],
    pub field: HeightField,
}

impl<'a> TiledHeightmap<'a> {
    /// Maximum dimension supported by the bounded PNG decoder.
    pub const MAX_SIDE: usize = MAX_MAP_SIDE;

    /// Source budget used by the PNG conversion path.
    pub const MAX_BYTES: usize = MAX_MAP_SIDE * MAX_MAP_SIDE * 2 + 4097;

    /// Decode P5 with 8-bit or big-endian 16-bit samples. Gana spacing and
    /// height-range comments are honored; external files default to 1 and 0..100.
    pub fn decode(bytes: &'a [u8]) -> Result<Self, String> {
        let fail = || "Invalid or unsupported binary PGM heightmap".to_string();
        let mut pos = 0;
        let mut spacing: f32 = 1.0;
        let mut range: [f32; 2] = [0.0, 100.0];
        let mut tokens = Vec::new();
        while tokens.len() < 4 {
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() && pos <= 4096 {
                pos += 1;
            }
            if pos >= bytes.len() || pos > 4096 {
                return Err(fail());
            }
            if bytes[pos] == b'#' {
                let start = pos + 1;
                while pos < bytes.len() && bytes[pos] != b'\n' && pos <= 4096 {
                    pos += 1;
                }
                if pos > 4096 || pos == bytes.len() {
                    return Err(fail());
                }
                let mut parts = std::str::from_utf8(&bytes[start..pos])
                    .map_err(|_| fail())?
                    .split_whitespace();
                match parts.next() {
                    Some("gana-spacing") => {
                        spacing = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?
                    }
                    Some("gana-height-range") => {
                        range[0] = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
                        range[1] = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
                    }
                    _ => {}
                }
                continue;
            }
            let start = pos;
            while pos < bytes.len()
                && !bytes[pos].is_ascii_whitespace()
                && bytes[pos] != b'#'
                && pos <= 4096
            {
                pos += 1;
            }
            if start == pos || pos > 4096 {
                return Err(fail());
            }
            tokens.push(std::str::from_utf8(&bytes[start..pos]).map_err(|_| fail())?);
        }
        if tokens[0] != "P5"
            || pos >= bytes.len()
            || !bytes[pos].is_ascii_whitespace()
            || !(0.01..=1000.0).contains(&spacing)
            || !range.iter().all(|v| v.is_finite())
            || range[0] >= range[1]
            || !(range[1] - range[0]).is_finite()
        {
            return Err(fail());
        }
        if bytes[pos] == b'\r' && bytes.get(pos + 1) == Some(&b'\n') {
            pos += 1;
        }
        pos += 1;
        let width: usize = tokens[1].parse().map_err(|_| fail())?;
        let depth: usize = tokens[2].parse().map_err(|_| fail())?;
        let max: u32 = tokens[3].parse().map_err(|_| fail())?;
        if width < 2 || depth < 2 || !(1..=65535).contains(&max) {
            return Err(fail());
        }
        let stride = if max < 256 { 1 } else { 2 };
        let pixels = &bytes[pos..];
        let expected = width
            .checked_mul(depth)
            .and_then(|n| n.checked_mul(stride))
            .ok_or_else(fail)?;
        if pixels.len() != expected {
            return Err(fail());
        }
        let map = Self {
            width,
            depth,
            spacing,
            range,
            max,
            stride,
            pixels,
            float_samples: None,
            source_range: range,
        };
        map.validate_samples()?;
        Ok(map)
    }

    /// Borrow elevations in meters without quantizing them to integer pixels.
    /// The range controls subsequent height remapping through `with_sampling`.
    pub fn from_samples(
        width: usize,
        depth: usize,
        spacing: f32,
        samples: &'a [f32],
    ) -> Result<Self, String> {
        if width < 2
            || depth < 2
            || width.checked_mul(depth) != Some(samples.len())
            || !(0.01..=1000.).contains(&spacing)
            || samples.iter().any(|v| !v.is_finite() || v.abs() > 10000.)
        {
            return Err("Invalid floating-point heightmap".into());
        }
        let min = samples.iter().copied().fold(f32::INFINITY, f32::min);
        let max = samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let range = if min == max {
            if min >= 9999. {
                [min - 1., min]
            } else {
                [min, min + 1.]
            }
        } else {
            [min, max]
        };
        Ok(Self {
            width,
            depth,
            spacing,
            range,
            source_range: range,
            max: 1,
            stride: 1,
            pixels: &[],
            float_samples: Some(samples),
        })
    }
    fn validate_samples(&self) -> Result<(), String> {
        if self.float_samples.is_some() {
            if (0..self.width * self.depth).any(|i| {
                let h = self.sample(i);
                !h.is_finite() || h.abs() > 10000.
            }) {
                return Err("Invalid heightmap sample".into());
            }
            return Ok(());
        }
        for index in 0..self.width * self.depth {
            let value = self.sample(index);
            if !value.is_finite() || value.abs() > 10000.0 || self.raw(index) > self.max {
                return Err("Invalid heightmap sample".into());
            }
        }
        Ok(())
    }

    /// Override spacing or height range without resampling source pixels.
    pub fn with_sampling(
        mut self,
        spacing: Option<f32>,
        range: Option<[f32; 2]>,
    ) -> Result<Self, String> {
        if let Some(spacing) = spacing {
            if !(0.01..=1000.0).contains(&spacing) {
                return Err("Invalid heightmap spacing".into());
            }
            self.spacing = spacing;
        }
        if let Some(range) = range {
            if !range.iter().all(|v| v.is_finite())
                || range[0] >= range[1]
                || !(range[1] - range[0]).is_finite()
            {
                return Err("Invalid heightmap range".into());
            }
            self.range = range;
            self.validate_samples()?;
        }
        Ok(self)
    }

    fn raw(&self, index: usize) -> u32 {
        let offset = index * self.stride;
        if self.stride == 1 {
            u32::from(self.pixels[offset])
        } else {
            u32::from(u16::from_be_bytes([
                self.pixels[offset],
                self.pixels[offset + 1],
            ]))
        }
    }

    fn sample(&self, index: usize) -> f32 {
        if let Some(samples) = self.float_samples {
            let value = samples[index];
            if self.range == self.source_range {
                return value;
            }
            let t = (value - self.source_range[0]) / (self.source_range[1] - self.source_range[0]);
            return self.range[0] + (self.range[1] - self.range[0]) * t;
        }
        self.range[0] + (self.range[1] - self.range[0]) * (self.raw(index) as f32 / self.max as f32)
    }

    pub fn dimensions(&self) -> (usize, usize, f32) {
        (self.width, self.depth, self.spacing)
    }

    pub fn height_range(&self) -> [f32; 2] {
        self.range
    }

    fn field(&self, x: usize, z: usize, width: usize, depth: usize) -> Result<HeightField, String> {
        let mut heights = Vec::with_capacity(width * depth);
        for row in z..z + depth {
            for col in x..x + width {
                heights.push(self.sample(row * self.width + col));
            }
        }
        HeightField::new(width, depth, self.spacing, heights)
    }

    pub(super) fn single_field(&self) -> Result<HeightField, String> {
        if self.width > MAX_TERRAIN_SIDE || self.depth > MAX_TERRAIN_SIDE {
            return Err("Heightmap exceeds a single terrain field; use tiles".into());
        }
        self.field(0, 0, self.width, self.depth)
    }

    /// Number of tiles on each axis for the requested tile size.
    pub fn tile_grid(&self, tile_side: usize) -> Result<[usize; 2], String> {
        Self::grid_for_dimensions(self.width, self.depth, tile_side)
    }

    /// Plan a tile grid without decoding the source again.
    pub fn grid_for_dimensions(
        width: usize,
        depth: usize,
        tile_side: usize,
    ) -> Result<[usize; 2], String> {
        if width < 2 || depth < 2 {
            return Err("Invalid heightmap dimensions".into());
        }
        if !(2..=MAX_TERRAIN_SIDE).contains(&tile_side) {
            return Err("Invalid terrain tile size".into());
        }
        let step = tile_side - 1;
        let nx = (width - 1).div_ceil(step);
        let nz = (depth - 1).div_ceil(step);

        Ok([nx, nz])
    }

    /// Split into fields of at most `tile_side` samples per axis. Neighboring
    /// tiles share their border samples. Centers are relative to the full map.
    pub fn tiles(&self, tile_side: usize) -> Result<Vec<TerrainHeightTile>, String> {
        let [nx, nz] = self.tile_grid(tile_side)?;
        let step = tile_side - 1;
        let count = nx.checked_mul(nz).ok_or("Terrain tile count overflow")?;
        let mut tiles = Vec::new();
        tiles
            .try_reserve_exact(count)
            .map_err(|_| "Insufficient memory for terrain tiles")?;
        for z in 0..nz {
            for x in 0..nx {
                let (sx, sz) = (x * step, z * step);
                let (width, depth) = (
                    tile_side.min(self.width - sx),
                    tile_side.min(self.depth - sz),
                );
                let center = [
                    (sx as f32 + (width - 1) as f32 * 0.5 - (self.width - 1) as f32 * 0.5)
                        * self.spacing,
                    0.0,
                    (sz as f32 + (depth - 1) as f32 * 0.5 - (self.depth - 1) as f32 * 0.5)
                        * self.spacing,
                ];
                tiles.push(TerrainHeightTile {
                    grid: [x, z],
                    center,
                    field: self.field(sx, sz, width, depth)?,
                });
            }
        }
        Ok(tiles)
    }
}

impl crate::Scene {
    /// Export adjoining, unrotated terrain objects as a 16-bit binary PGM.
    /// Reject gaps, overlaps with different heights and incompatible spacing.
    /// The result is centered on the selected extent when imported again.
    pub fn encode_tiled_heightmap_pgm(&self, objects: &[u64]) -> Result<Vec<u8>, String> {
        use std::collections::{BTreeSet, HashMap};
        if objects.is_empty() {
            return Err("Select at least one terrain object".into());
        }
        let mut seen = BTreeSet::new();
        let mut objects_by_id = HashMap::new();
        objects_by_id
            .try_reserve(self.objects.len())
            .map_err(|_| "Insufficient memory for terrain object index")?;
        for object in &self.objects {
            objects_by_id.insert(object.id, object);
        }
        let mut fields_by_mesh = HashMap::new();
        fields_by_mesh
            .try_reserve(self.terrains.len())
            .map_err(|_| "Insufficient memory for terrain index")?;
        for terrain in &self.terrains {
            fields_by_mesh.insert(terrain.mesh, &terrain.field);
        }
        let mut fields = Vec::with_capacity(objects.len());
        let mut spacing = None;
        let (mut min_x, mut min_z) = (f64::INFINITY, f64::INFINITY);
        for &id in objects {
            if !seen.insert(id) {
                return Err("Duplicate terrain object".into());
            }
            let object = objects_by_id.get(&id).ok_or("Unknown terrain object")?;
            if object.parent.is_some()
                || object.transform.rotation != [0.0; 3]
                || object.transform.scale != [1.0; 3]
                || object.transform.position[1] != 0.0
                || !object.transform.position.iter().all(|v| v.is_finite())
            {
                return Err(
                    "Terrain export requires unparented, unrotated, unit-scale objects at Y=0"
                        .into(),
                );
            }
            let field = object
                .mesh
                .and_then(|mesh| fields_by_mesh.get(&mesh).copied())
                .ok_or("Object is not terrain")?;
            let (width, depth, step) = field.dimensions();
            if spacing.is_some_and(|s| s != step) {
                return Err("Terrain spacing differs".into());
            }
            spacing = Some(step);
            let x = f64::from(object.transform.position[0])
                - (width - 1) as f64 * f64::from(step) * 0.5;
            let z = f64::from(object.transform.position[2])
                - (depth - 1) as f64 * f64::from(step) * 0.5;
            min_x = min_x.min(x);
            min_z = min_z.min(z);
            fields.push((field, x, z));
        }
        let spacing = spacing.unwrap();
        let step = f64::from(spacing);
        let mut placements = Vec::with_capacity(fields.len());
        let (mut width, mut depth) = (0, 0);
        for (field, x, z) in fields {
            let (gx, gz) = ((x - min_x) / step, (z - min_z) / step);
            if (gx - gx.round()).abs() > 0.001
                || (gz - gz.round()).abs() > 0.001
                || !gx.is_finite()
                || !gz.is_finite()
                || gx < 0.0
                || gz < 0.0
                || gx >= usize::MAX as f64
                || gz >= usize::MAX as f64
            {
                return Err("Terrain objects do not align to a supported sample grid".into());
            }
            let (x, z) = (gx.round() as usize, gz.round() as usize);
            let (w, d, _) = field.dimensions();
            width = width.max(x.checked_add(w).ok_or("Heightmap width overflow")?);
            depth = depth.max(z.checked_add(d).ok_or("Heightmap depth overflow")?);
            placements.push((field, x, z));
        }
        let sample_count = width
            .checked_mul(depth)
            .ok_or("Heightmap sample count overflow")?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(sample_count)
            .map_err(|_| "Insufficient memory for heightmap export")?;
        samples.resize(sample_count, None);
        for (field, x, z) in placements {
            let (w, d, _) = field.dimensions();
            for row in 0..d {
                for col in 0..w {
                    let height = field.heights()[row * w + col];
                    let sample = &mut samples[(z + row) * width + x + col];
                    if sample.is_some_and(|previous| previous != height) {
                        return Err("Terrain tiles have mismatched overlapping heights".into());
                    }
                    *sample = Some(height);
                }
            }
        }
        let samples = samples
            .into_iter()
            .collect::<Option<Vec<f32>>>()
            .ok_or("Terrain selection has gaps")?;
        let min = samples.iter().copied().fold(f32::INFINITY, f32::min);
        let max = samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let max = if max == min { min + 1.0 } else { max };
        let mut out = format!("P5\n# gana-spacing {spacing}\n# gana-height-range {min} {max}\n{width} {depth}\n65535\n").into_bytes();
        let bytes = samples
            .len()
            .checked_mul(2)
            .ok_or("Heightmap byte count overflow")?;
        out.try_reserve(bytes)
            .map_err(|_| "Insufficient memory for heightmap export")?;
        for height in samples {
            let sample = (((height - min) / (max - min)).clamp(0.0, 1.0) * 65535.0).round() as u16;
            out.extend_from_slice(&sample.to_be_bytes());
        }
        Ok(out)
    }

    /// Append all heightmap tiles as terrain objects in one transaction. Existing
    /// scene data is preserved if any tile cannot be installed.
    pub fn append_tiled_heightmap(
        &mut self,
        name: &str,
        map: &TiledHeightmap<'_>,
        tile_side: usize,
    ) -> Result<Vec<u64>, String> {
        if name.trim().is_empty() || name.len() > 900 || name.chars().any(char::is_control) {
            return Err("Invalid terrain name".into());
        }
        let tiles = map.tiles(tile_side)?;

        let mut next = self.clone();
        let first = next.next_id().ok_or("No object IDs available")?;
        let count = u64::try_from(tiles.len()).map_err(|_| "Terrain tile count overflow")?;
        first
            .checked_add(count.saturating_sub(1))
            .ok_or("No object IDs available")?;
        let mut assets: std::collections::HashMap<_, _> = next
            .assets
            .iter()
            .enumerate()
            .map(|(index, asset)| (asset.id, index))
            .collect();
        let mut terrains: std::collections::HashMap<_, _> = next
            .terrains
            .iter()
            .enumerate()
            .map(|(index, terrain)| (terrain.mesh, index))
            .collect();
        let mut ids = Vec::new();
        ids.try_reserve_exact(tiles.len())
            .map_err(|_| "Insufficient memory for terrain IDs")?;
        next.objects
            .try_reserve(tiles.len())
            .map_err(|_| "Insufficient memory for terrain objects")?;
        for (index, tile) in tiles.into_iter().enumerate() {
            let id = first + index as u64;
            let tile_name = format!("{name} [{},{}]", tile.grid[0], tile.grid[1]);
            let asset = crate::MeshAsset::new(tile_name.clone(), tile.field.to_mesh()?)?;
            let mesh = asset.id;
            if let Some(&i) = terrains.get(&mesh) {
                if next.terrains[i].field != tile.field {
                    return Err("Terrain conflicts with an existing terrain".into());
                }
            } else {
                terrains.insert(mesh, next.terrains.len());
                next.terrains.push(crate::TerrainAsset {
                    mesh,
                    field: tile.field,
                });
            }
            if let Some(&i) = assets.get(&mesh) {
                if next.assets[i].mesh != asset.mesh {
                    return Err("Mesh asset ID collision".into());
                }
            } else {
                assets.insert(mesh, next.assets.len());
                next.assets.push(asset);
            }
            next.objects.push(crate::SceneObject {
                id,
                parent: None,
                mesh: Some(mesh),
                material: None,
                name: tile_name,
                transform: crate::Transform {
                    position: tile.center,
                    ..Default::default()
                },
            });
            ids.push(id);
        }
        *self = next;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn floating_samples_preserve_precision_and_remap_explicitly() {
        let samples = [-3.125, 0., 1.25, 80.125, 2., 3.];
        let map = TiledHeightmap::from_samples(3, 2, 2.5, &samples).unwrap();
        let tiles = map.tiles(2).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].field.heights(), &[-3.125, 0., 80.125, 2.]);
        assert_eq!(tiles[0].field.heights()[1], tiles[1].field.heights()[0]);
        let remapped = map.with_sampling(Some(5.), Some([0., 83.25])).unwrap();
        assert_eq!(remapped.dimensions(), (3, 2, 5.));
        assert_eq!(remapped.tiles(3).unwrap()[0].field.heights()[0], 0.);
        assert!(TiledHeightmap::from_samples(2, 2, 1., &[0., 1., f32::NAN, 2.]).is_err());
        assert!(TiledHeightmap::from_samples(2, 2, 1., &[0., 1.]).is_err());
    }
    use super::*;

    #[test]
    fn tiles_share_exact_border_samples_and_world_positions() {
        let mut bytes = b"P5\n# gana-spacing 2\n# gana-height-range -10 10\n4 3\n255\n".to_vec();
        bytes.extend(0..12);
        let map = TiledHeightmap::decode(&bytes).unwrap();
        assert_eq!(map.dimensions(), (4, 3, 2.0));
        let tiles = map.tiles(3).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[1].grid, [1, 0]);
        assert_eq!(tiles[1].field.dimensions(), (2, 3, 2.0));
        for z in 0..3 {
            let a = tiles[0].field.grid_position(2, z);
            let b = tiles[1].field.grid_position(0, z);
            for axis in 0..3 {
                assert_eq!(
                    a[axis] + tiles[0].center[axis],
                    b[axis] + tiles[1].center[axis]
                );
            }
        }
        assert!(map.tiles(1).is_err());
        assert!(map.tiles(2).is_ok());
    }

    #[test]
    fn preserves_sixteen_bit_samples_and_rejects_invalid_maps() {
        let mut bytes = b"P5\r\n2 2\r\n65535\r\n".to_vec();
        bytes.extend([0, 10, 0, 32, 128, 0, 255, 255]);
        let field = TiledHeightmap::decode(&bytes)
            .unwrap()
            .single_field()
            .unwrap();
        assert_eq!(field.heights()[3], 100.0);
        assert!(field.heights()[0] > 0.0);
        bytes.pop();
        assert!(TiledHeightmap::decode(&bytes).is_err());
        assert!(TiledHeightmap::decode(b"P5\n4098 2\n255\n").is_err());
        assert!(TiledHeightmap::decode(b"P5\n2 2\n10\n\0\0\0\x0b").is_err());
    }

    #[test]
    fn tiles_beyond_old_scene_limit_preserve_single_field_api() {
        let mut bytes = b"P5\n258 2\n255\n".to_vec();
        bytes.extend(vec![0; 258 * 2]);
        let map = TiledHeightmap::decode(&bytes).unwrap();
        assert!(map.single_field().is_err());
        assert!(HeightField::decode_pgm(&bytes).is_err());
        assert_eq!(map.tiles(257).unwrap().len(), 2);
        assert_eq!(map.tiles(2).unwrap().len(), 257);
    }

    #[test]
    fn wide_heightmap_round_trips_beyond_png_dimension_budget() {
        let mut bytes = b"P5\n4101 2\n255\n".to_vec();
        bytes.extend((0..8202).map(|i| (i % 251) as u8));
        let map = TiledHeightmap::decode(&bytes).unwrap();
        assert_eq!(map.tile_grid(257).unwrap(), [17, 1]);
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Wide", &map, 257).unwrap();
        let encoded = scene.encode_tiled_heightmap_pgm(&ids).unwrap();
        let restored = TiledHeightmap::decode(&encoded).unwrap();
        assert_eq!(restored.dimensions(), (4101, 2, 1.0));
    }

    #[test]
    fn sampling_overrides_preserve_pixels_and_validate_bounds() {
        let mut bytes = b"P5\n2 2\n255\n".to_vec();
        bytes.extend([0, 127, 128, 255]);
        let map = TiledHeightmap::decode(&bytes)
            .unwrap()
            .with_sampling(Some(4.0), Some([-5.0, 15.0]))
            .unwrap();
        let field = map.single_field().unwrap();
        assert_eq!(field.dimensions(), (2, 2, 4.0));
        assert_eq!(field.heights()[0], -5.0);
        assert_eq!(field.heights()[3], 15.0);
        assert!(TiledHeightmap::decode(&bytes)
            .unwrap()
            .with_sampling(Some(f32::NAN), None)
            .is_err());
        assert!(TiledHeightmap::decode(&bytes)
            .unwrap()
            .with_sampling(None, Some([1.0, 1.0]))
            .is_err());
        assert!(TiledHeightmap::decode(&bytes)
            .unwrap()
            .with_sampling(None, Some([0.0, 10001.0]))
            .is_err());
    }

    #[test]
    fn scene_installation_is_atomic_and_shares_identical_tiles() {
        let mut bytes = b"P5\n5 3\n255\n".to_vec();
        bytes.extend([0; 15]);
        let map = TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        assert!(scene.append_tiled_heightmap("", &map, 3).is_err());
        assert!(scene.objects.is_empty());
        let ids = scene.append_tiled_heightmap("Ground", &map, 3).unwrap();
        assert_eq!(ids, vec![1, 2]);
        assert_eq!(scene.terrains.len(), 1);
        assert_eq!(scene.objects[0].mesh, scene.objects[1].mesh);
        assert_eq!(scene.objects[0].transform.position, [-1.0, 0.0, 0.0]);
        assert_eq!(scene.objects[1].transform.position, [1.0, 0.0, 0.0]);
        let text = crate::scene_io::encode(&scene).unwrap();
        let restored = crate::scene_io::decode(&text).unwrap();
        assert_eq!(restored.objects, scene.objects);
        assert_eq!(restored.terrains, scene.terrains);
        scene.objects[0].id = u64::MAX;
        let count = scene.objects.len();
        assert!(scene.append_tiled_heightmap("Ground", &map, 3).is_err());
        assert_eq!(scene.objects.len(), count);
    }

    #[test]
    fn tiled_export_round_trips_and_rejects_gaps_and_seam_edits() {
        let mut bytes = b"P5\n# gana-spacing 2\n5 3\n255\n".to_vec();
        bytes.extend(0..15);
        let map = TiledHeightmap::decode(&bytes).unwrap();
        let mut scene = crate::Scene::default();
        let ids = scene.append_tiled_heightmap("Ridge", &map, 3).unwrap();
        let encoded = scene.encode_tiled_heightmap_pgm(&ids).unwrap();
        let restored = TiledHeightmap::decode(&encoded).unwrap();
        assert_eq!(restored.dimensions(), (5, 3, 2.0));
        let original_tiles = map.tiles(3).unwrap();
        for (a, b) in original_tiles.iter().zip(restored.tiles(3).unwrap()) {
            for (&x, &y) in a.field.heights().iter().zip(b.field.heights()) {
                assert!((x - y).abs() < 0.001);
            }
        }
        assert!(scene.encode_tiled_heightmap_pgm(&[ids[0], ids[0]]).is_err());
        let original = scene.objects[1].transform.clone();
        scene.objects[1].transform.position[0] += 1.0;
        assert!(scene
            .encode_tiled_heightmap_pgm(&ids)
            .unwrap_err()
            .contains("align"));
        scene.objects[1].transform = original.clone();
        scene.objects[1].transform.position[0] += 4.0;
        assert!(scene
            .encode_tiled_heightmap_pgm(&ids)
            .unwrap_err()
            .contains("gaps"));
        scene.objects[1].transform = original;
        let field = scene.terrain(scene.objects[1].mesh.unwrap()).unwrap();
        let (w, d, step) = field.dimensions();
        let mut heights = field.heights().to_vec();
        heights[0] += 1.0;
        let field = HeightField::new(w, d, step, heights).unwrap();
        let mesh = field.to_mesh().unwrap().content_id();
        scene
            .add_terrain_asset("Edited".into(), crate::TerrainAsset { mesh, field })
            .unwrap();
        scene.objects[1].mesh = Some(mesh);
        assert!(scene
            .encode_tiled_heightmap_pgm(&ids)
            .unwrap_err()
            .contains("mismatched"));
        scene.objects[1].transform.rotation[1] = 90.0;
        assert!(scene
            .encode_tiled_heightmap_pgm(&ids)
            .unwrap_err()
            .contains("unrotated"));
    }

    #[test]
    #[ignore = "Synthetic heightmap timing, run explicitly in release mode"]
    fn benchmark_tiled_heightmap_decode() {
        use std::{hint::black_box, time::Instant};
        let mut bytes = b"P5\n1025 1025\n255\n".to_vec();
        bytes.extend((0..1025 * 1025).map(|i| (i % 251) as u8));
        let start = Instant::now();
        for _ in 0..5 {
            let map = TiledHeightmap::decode(black_box(&bytes)).unwrap();
            black_box(map.tiles(257).unwrap());
        }
        eprintln!(
            "5 synthetic 1025x1025 PGM decodes and tile builds: {:?}",
            start.elapsed()
        );
    }
}
