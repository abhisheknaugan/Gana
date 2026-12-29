//! Projected GeoTIFF elevation import for terrain authoring.
use std::{borrow::Cow, collections::HashMap, path::Path};

// TIFF LZW uses MSB-first codes and increases code width one entry early.
fn decode_lzw(source: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let invalid = || "Invalid TIFF LZW block".to_owned();
    let mut output = Vec::new();
    output.try_reserve_exact(expected).map_err(|_| invalid())?;
    let mut prefix = [0u16; 4096];
    let mut suffix = [0u8; 4096];
    let mut stack = [0u8; 4096];
    let mut next = 258usize;
    let mut width = 9u32;
    let mut previous = None;
    let (mut input, mut bits, mut available) = (0usize, 0u32, 0u32);
    loop {
        while available < width {
            bits = (bits << 8) | u32::from(*source.get(input).ok_or_else(invalid)?);
            input += 1;
            available += 8;
        }
        available -= width;
        let code = ((bits >> available) & ((1 << width) - 1)) as usize;
        bits &= (1 << available) - 1;
        if code == 256 {
            next = 258;
            width = 9;
            previous = None;
            continue;
        }
        if code == 257 {
            return if output.len() == expected {
                Ok(output)
            } else {
                Err(invalid())
            };
        }
        let special = code == next && previous.is_some();
        let mut current = if special {
            previous.ok_or_else(invalid)?
        } else {
            code
        };
        if current >= next || current == 256 || current == 257 {
            return Err(invalid());
        }
        let mut length = 0;
        while current >= 258 {
            if current >= next || length >= stack.len() {
                return Err(invalid());
            }
            stack[length] = suffix[current];
            length += 1;
            current = usize::from(prefix[current]);
        }
        if current >= 256 || length >= stack.len() {
            return Err(invalid());
        }
        let first = current as u8;
        stack[length] = first;
        length += 1;
        if length + usize::from(special) > expected.saturating_sub(output.len()) {
            return Err(invalid());
        }
        output.extend(stack[..length].iter().rev());
        if special {
            output.push(first);
        }
        if let Some(prior) = previous {
            if next < 4096 {
                prefix[next] = prior as u16;
                suffix[next] = first;
                next += 1;
                if next == (1 << width) - 1 && width < 12 {
                    width += 1;
                }
            }
        }
        previous = Some(code);
    }
}

// TIFF compression is applied independently to each strip or tile.
fn decode_block(
    source: &[u8],
    expected: usize,
    compression: u32,
    predictor: u32,
    sample_size: usize,
    row_samples: usize,
    little: bool,
) -> Result<Cow<'_, [u8]>, String> {
    let invalid = || "Invalid or unsupported GeoTIFF block".to_owned();
    let mut decoded = match compression {
        1 => Cow::Borrowed(source.get(..expected).ok_or_else(invalid)?),
        5 if expected <= source.len().saturating_mul(4096) => {
            Cow::Owned(decode_lzw(source, expected)?)
        }
        8 | 32946 if expected <= source.len().saturating_mul(1032) => Cow::Owned(
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(source, expected)
                .map_err(|_| invalid())?,
        ),
        _ => return Err(invalid()),
    };
    if decoded.len() != expected {
        return Err(invalid());
    }
    if predictor == 1 {
        return Ok(decoded);
    }
    if !matches!(predictor, 2 | 3) || !matches!(sample_size, 1 | 2 | 4) {
        return Err(invalid());
    }
    let stride = row_samples.checked_mul(sample_size).ok_or_else(invalid)?;
    if stride == 0 || !expected.is_multiple_of(stride) {
        return Err(invalid());
    }
    if predictor == 3 {
        let mut scratch = vec![0; stride];
        for row in decoded.to_mut().chunks_exact_mut(stride) {
            for i in 1..stride {
                row[i] = row[i].wrapping_add(row[i - 1]);
            }
            scratch.copy_from_slice(row);
            for x in 0..row_samples {
                for byte in 0..sample_size {
                    let plane = if little { sample_size - 1 - byte } else { byte };
                    row[x * sample_size + byte] = scratch[plane * row_samples + x];
                }
            }
        }
        return Ok(decoded);
    }
    for row in decoded.to_mut().chunks_exact_mut(stride) {
        for x in 1..row_samples {
            let at = x * sample_size;
            let prev = at - sample_size;
            match sample_size {
                1 => row[at] = row[at].wrapping_add(row[prev]),
                2 => {
                    let read = |p: usize| {
                        let b = [row[p], row[p + 1]];
                        if little {
                            u16::from_le_bytes(b)
                        } else {
                            u16::from_be_bytes(b)
                        }
                    };
                    let value = read(at).wrapping_add(read(prev));
                    let b = if little {
                        value.to_le_bytes()
                    } else {
                        value.to_be_bytes()
                    };
                    row[at..at + 2].copy_from_slice(&b);
                }
                4 => {
                    let read = |p: usize| {
                        let b = [row[p], row[p + 1], row[p + 2], row[p + 3]];
                        if little {
                            u32::from_le_bytes(b)
                        } else {
                            u32::from_be_bytes(b)
                        }
                    };
                    let value = read(at).wrapping_add(read(prev));
                    let b = if little {
                        value.to_le_bytes()
                    } else {
                        value.to_be_bytes()
                    };
                    row[at..at + 4].copy_from_slice(&b);
                }
                _ => return Err(invalid()),
            }
        }
    }
    Ok(decoded)
}

/// A north-up, square-pixel elevation raster in projected meter coordinates.
/// Samples are retained in source order and units. Reprojection is not performed.
#[derive(Clone, Debug)]
pub struct ElevationRaster {
    width: usize,
    depth: usize,
    spacing: f32,
    epsg: u16,
    first_sample: Option<[f64; 2]>,
    samples: Vec<f32>,
}

impl ElevationRaster {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::decode(&std::fs::read(path).map_err(|e| e.to_string())?)
    }

    /// Decode a single-band classic TIFF with projected meter
    /// GeoKeys and square north-up pixels. Reject missing data and unsupported
    /// layouts rather than silently treating them as valid elevations.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let invalid = || "Invalid or unsupported elevation GeoTIFF".to_owned();
        let little = match bytes.get(..4) {
            Some([b'I', b'I', 42, 0]) => true,
            Some([b'M', b'M', 0, 42]) => false,
            _ => return Err(invalid()),
        };
        let u16_at = |p: usize| -> Option<u16> {
            let b = bytes.get(p..p.checked_add(2)?)?.try_into().ok()?;
            Some(if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            })
        };
        let u32_at = |p: usize| -> Option<u32> {
            let b = bytes.get(p..p.checked_add(4)?)?.try_into().ok()?;
            Some(if little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            })
        };
        let ifd = u32_at(4).ok_or_else(invalid)? as usize;
        let count = u16_at(ifd).ok_or_else(invalid)? as usize;
        let mut tags = HashMap::new();
        for i in 0..count {
            let p = ifd.checked_add(2 + i * 12).ok_or_else(invalid)?;
            let tag = u16_at(p).ok_or_else(invalid)?;
            let ty = u16_at(p + 2).ok_or_else(invalid)?;
            let n = u32_at(p + 4).ok_or_else(invalid)? as usize;
            let size = match ty {
                1 | 2 => 1,
                3 => 2,
                4 | 11 => 4,
                12 => 8,
                _ => continue,
            };
            let len = n.checked_mul(size).ok_or_else(invalid)?;
            let start = if len <= 4 {
                p + 8
            } else {
                u32_at(p + 8).ok_or_else(invalid)? as usize
            };
            if bytes
                .get(start..start.checked_add(len).ok_or_else(invalid)?)
                .is_none()
                || tags.insert(tag, (ty, n, start)).is_some()
            {
                return Err(invalid());
            }
        }
        let integers = |tag: u16| -> Option<Vec<u32>> {
            let &(ty, n, start) = tags.get(&tag)?;
            match ty {
                3 => (0..n)
                    .map(|i| u16_at(start + i * 2).map(u32::from))
                    .collect(),
                4 => (0..n).map(|i| u32_at(start + i * 4)).collect(),
                _ => None,
            }
        };
        let one = |tag| integers(tag).and_then(|v| v.first().copied());
        let compression = one(259).ok_or_else(invalid)?;
        let predictor = one(317).unwrap_or(1);
        if !matches!(compression, 1 | 5 | 8 | 32946)
            || one(277).unwrap_or(1) != 1
            || one(274).unwrap_or(1) != 1
            || one(284).unwrap_or(1) != 1
            || one(262).unwrap_or(1) != 1
            || tags.contains_key(&34264)
        {
            return Err(invalid());
        }
        let width = one(256).ok_or_else(invalid)? as usize;
        let depth = one(257).ok_or_else(invalid)? as usize;
        let bits = one(258).ok_or_else(invalid)?;
        let format = one(339).unwrap_or(1);
        let sample_size = match (format, bits) {
            (1 | 2, 16) => 2,
            (1..=3, 32) => 4,
            (1, 8) => 1,
            _ => return Err(invalid()),
        };
        if !matches!(predictor, 1..=3)
            || (predictor == 2 && format == 3)
            || (predictor == 3 && format != 3)
        {
            return Err("Unsupported GeoTIFF predictor".into());
        }
        let count = width.checked_mul(depth).ok_or_else(invalid)?;
        if width < 2
            || depth < 2
            || count.checked_mul(sample_size).is_none_or(|n| {
                n > bytes.len().saturating_mul(match compression {
                    1 => 1,
                    5 => 4096,
                    _ => 1032,
                })
            })
        {
            return Err(invalid());
        }
        let keys = integers(34735).ok_or("GeoTIFF needs projected meter GeoKeys")?;
        if keys.len() < 4 || keys.len() < 4 + keys[3] as usize * 4 {
            return Err(invalid());
        }
        let key = |id| {
            keys[4..4 + keys[3] as usize * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .find(|k| k[0] == id && k[1] == 0 && k[2] == 1)
                .map(|k| k[3])
        };
        if key(1024) != Some(1)
            || key(3076) != Some(9001)
            || key(4099).is_some_and(|unit| unit != 9001)
        {
            return Err("GeoTIFF must use a projected coordinate system in meters".into());
        }
        let epsg = key(3072)
            .and_then(|v| u16::try_from(v).ok())
            .filter(|&v| v != 0 && v != 32767)
            .ok_or("GeoTIFF needs a projected EPSG code")?;
        let &(ty, n, start) = tags.get(&33550).ok_or("GeoTIFF needs pixel scale")?;
        if ty != 12 || n < 2 {
            return Err(invalid());
        }
        let double = |p: usize| -> Option<f64> {
            let b = bytes.get(p..p.checked_add(8)?)?.try_into().ok()?;
            Some(if little {
                f64::from_le_bytes(b)
            } else {
                f64::from_be_bytes(b)
            })
        };
        let sx = double(start).ok_or_else(invalid)?;
        let sy = double(start + 8).ok_or_else(invalid)?;
        if !sx.is_finite()
            || !sy.is_finite()
            || sx <= 0.
            || sy <= 0.
            || (sx - sy).abs() > sx * 0.0001
            || !(0.01..=1000.).contains(&sx)
        {
            return Err("GeoTIFF requires square pixels with valid meter spacing".into());
        }
        let first_sample = if let Some(&(ty, n, start)) = tags.get(&33922) {
            if ty != 12 || n != 6 {
                return Err(invalid());
            }
            let i = double(start).ok_or_else(invalid)?;
            let j = double(start + 8).ok_or_else(invalid)?;
            let x = double(start + 24).ok_or_else(invalid)?;
            let y = double(start + 32).ok_or_else(invalid)?;
            let offset = match key(1025).unwrap_or(1) {
                1 => 0.5, // PixelIsArea
                2 => 0.,  // PixelIsPoint
                _ => return Err(invalid()),
            };
            let origin = [x + (offset - i) * sx, y - (offset - j) * sy];
            if !origin.iter().all(|v| v.is_finite()) {
                return Err(invalid());
            }
            Some(origin)
        } else {
            None
        };
        let nodata = if let Some(&(ty, n, start)) = tags.get(&42113) {
            if ty != 2 {
                return Err(invalid());
            }
            let text = std::str::from_utf8(&bytes[start..start + n]).map_err(|_| invalid())?;
            Some(
                text.trim_matches(|c: char| c == '\0' || c.is_whitespace())
                    .parse::<f32>()
                    .map_err(|_| invalid())?,
            )
        } else {
            None
        };
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| "Not enough memory for elevation raster")?;
        samples.resize(count, f32::NAN);
        let mut pixel = |x: usize, y: usize, data: &[u8], p: usize| -> Result<(), String> {
            let read16 = || -> Option<u16> {
                let b = data.get(p..p.checked_add(2)?)?.try_into().ok()?;
                Some(if little {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                })
            };
            let read32 = || -> Option<u32> {
                let b = data.get(p..p.checked_add(4)?)?.try_into().ok()?;
                Some(if little {
                    u32::from_le_bytes(b)
                } else {
                    u32::from_be_bytes(b)
                })
            };
            let h = match (format, bits) {
                (1, 8) => f32::from(*data.get(p).ok_or_else(invalid)?),
                (1, 16) => read16().ok_or_else(invalid)? as f32,
                (2, 16) => read16().ok_or_else(invalid)? as i16 as f32,
                (1, 32) => read32().ok_or_else(invalid)? as f32,
                (2, 32) => read32().ok_or_else(invalid)? as i32 as f32,
                (3, 32) => f32::from_bits(read32().ok_or_else(invalid)?),
                _ => return Err(invalid()),
            };
            if !h.is_finite() || h.abs() > 10000. || nodata.is_some_and(|n| n == h) {
                return Err("GeoTIFF contains missing or out-of-range elevations".into());
            }
            samples[y * width + x] = h;
            Ok(())
        };
        if let (Some(tw), Some(th), Some(offsets), Some(counts)) =
            (one(322), one(323), integers(324), integers(325))
        {
            let (tw, th) = (tw as usize, th as usize);
            if tw == 0
                || th == 0
                || offsets.len() != width.div_ceil(tw) * depth.div_ceil(th)
                || counts.len() != offsets.len()
            {
                return Err(invalid());
            }
            let across = width.div_ceil(tw);
            for (i, (&offset, &size)) in offsets.iter().zip(&counts).enumerate() {
                let needed = tw
                    .checked_mul(th)
                    .and_then(|n| n.checked_mul(sample_size))
                    .ok_or_else(invalid)?;
                if compression == 1 && (size as usize) < needed {
                    return Err(invalid());
                }
                let start = offset as usize;
                let source = bytes
                    .get(start..start.checked_add(size as usize).ok_or_else(invalid)?)
                    .ok_or_else(invalid)?;
                let block = decode_block(
                    source,
                    needed,
                    compression,
                    predictor,
                    sample_size,
                    tw,
                    little,
                )?;
                for dy in 0..th.min(depth - i / across * th) {
                    for dx in 0..tw.min(width - i % across * tw) {
                        pixel(
                            i % across * tw + dx,
                            i / across * th + dy,
                            &block,
                            (dy * tw + dx) * sample_size,
                        )?;
                    }
                }
            }
        } else {
            let offsets = integers(273).ok_or_else(invalid)?;
            let counts = integers(279).ok_or_else(invalid)?;
            let rows = one(278).ok_or_else(invalid)? as usize;
            if rows == 0 || offsets.len() != depth.div_ceil(rows) || counts.len() != offsets.len() {
                return Err(invalid());
            }
            for (i, (&offset, &size)) in offsets.iter().zip(&counts).enumerate() {
                let rows = rows.min(depth - i * rows);
                let needed = width
                    .checked_mul(rows)
                    .and_then(|n| n.checked_mul(sample_size))
                    .ok_or_else(invalid)?;
                if compression == 1 && (size as usize) < needed {
                    return Err(invalid());
                }
                let start = offset as usize;
                let source = bytes
                    .get(start..start.checked_add(size as usize).ok_or_else(invalid)?)
                    .ok_or_else(invalid)?;
                let block = decode_block(
                    source,
                    needed,
                    compression,
                    predictor,
                    sample_size,
                    width,
                    little,
                )?;
                for dy in 0..rows {
                    for x in 0..width {
                        pixel(
                            x,
                            i * one(278).unwrap() as usize + dy,
                            &block,
                            (dy * width + x) * sample_size,
                        )?;
                    }
                }
            }
        }
        if samples.iter().any(|v| !v.is_finite()) {
            return Err(invalid());
        }
        Ok(Self {
            width,
            depth,
            spacing: sx as f32,
            epsg,
            first_sample,
            samples,
        })
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.depth)
    }
    pub fn spacing(&self) -> f32 {
        self.spacing
    }
    pub fn epsg(&self) -> u16 {
        self.epsg
    }
    /// Projected coordinates of the first sample center, when a tiepoint is present.
    pub fn first_sample(&self) -> Option<[f64; 2]> {
        self.first_sample
    }
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn heightmap(&self) -> Result<gana_core::TiledHeightmap<'_>, String> {
        gana_core::TiledHeightmap::from_samples(self.width, self.depth, self.spacing, &self.samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(
        little: bool,
        tiled: bool,
        epsg_units: u16,
        compression: u16,
        nodata: bool,
    ) -> Vec<u8> {
        let u16b = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let u32b = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let f64b = |v: f64| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let shorts = |values: &[u16]| values.iter().flat_map(|&v| u16b(v)).collect::<Vec<_>>();
        let mut tags = vec![
            (256, 3, shorts(&[2])),
            (257, 3, shorts(&[2])),
            (258, 3, shorts(&[32])),
            (259, 3, shorts(&[compression])),
            (262, 3, shorts(&[1])),
            (277, 3, shorts(&[1])),
            (339, 3, shorts(&[3])),
            (
                33550,
                12,
                [2.5, 2.5, 0.].into_iter().flat_map(f64b).collect(),
            ),
            (
                33922,
                12,
                [0., 0., 0., 100., 200., 0.]
                    .into_iter()
                    .flat_map(f64b)
                    .collect(),
            ),
            (
                34735,
                3,
                shorts(&[
                    1, 1, 0, 3, 1024, 0, 1, 1, 3072, 0, 1, 32604, 3076, 0, 1, epsg_units,
                ]),
            ),
        ];
        if tiled {
            tags.extend([
                (322, 3, shorts(&[2])),
                (323, 3, shorts(&[2])),
                (324, 4, u32b(0).to_vec()),
                (325, 4, u32b(16).to_vec()),
            ]);
        } else {
            tags.extend([
                (273, 4, u32b(0).to_vec()),
                (278, 3, shorts(&[2])),
                (279, 4, u32b(16).to_vec()),
            ]);
        }
        if nodata {
            tags.push((42113, 2, b"1.25\0".to_vec()));
        }
        tags.sort_by_key(|t| t.0);
        let mut bytes = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        bytes.extend(u16b(42));
        bytes.extend(u32b(8));
        bytes.extend(u16b(tags.len() as u16));
        let data_start = 8 + 2 + tags.len() * 12 + 4;
        let mut payload: Vec<u8> = Vec::new();
        let mut pixel_entry = 0;
        for (i, (tag, ty, data)) in tags.iter().enumerate() {
            let unit = match ty {
                2 => 1,
                3 => 2,
                4 => 4,
                12 => 8,
                _ => unreachable!(),
            };
            bytes.extend(u16b(*tag));
            bytes.extend(u16b(*ty));
            bytes.extend(u32b((data.len() / unit) as u32));
            if *tag == 273 || *tag == 324 {
                pixel_entry = 10 + i * 12 + 8;
            }
            if data.len() <= 4 {
                bytes.extend(data);
                bytes.resize(bytes.len() + 4 - data.len(), 0);
            } else {
                bytes.extend(u32b((data_start + payload.len()) as u32));
                payload.extend(data);
            }
        }
        bytes.extend(u32b(0));
        bytes.extend(payload);
        let offset = bytes.len() as u32;
        bytes[pixel_entry..pixel_entry + 4].copy_from_slice(&u32b(offset));
        for h in [-3.0f32, 0., 1.25, 80.125] {
            bytes.extend(u32b(h.to_bits()));
        }
        bytes
    }

    #[test]
    fn reads_projected_float_tiles_and_strips_in_both_byte_orders() {
        for little in [false, true] {
            for tiled in [false, true] {
                let raster =
                    ElevationRaster::decode(&fixture(little, tiled, 9001, 1, false)).unwrap();
                assert_eq!(raster.dimensions(), (2, 2));
                assert_eq!(raster.spacing(), 2.5);
                assert_eq!(raster.epsg(), 32604);
                assert_eq!(raster.first_sample(), Some([101.25, 198.75]));
                assert_eq!(raster.samples(), &[-3., 0., 1.25, 80.125]);
                assert_eq!(
                    raster.heightmap().unwrap().tiles(2).unwrap()[0]
                        .field
                        .heights(),
                    raster.samples()
                );
            }
        }
    }

    #[test]
    fn rejects_missing_data_wrong_units_compression_and_truncation() {
        assert!(ElevationRaster::decode(&fixture(true, true, 9001, 1, true)).is_err());
        assert!(ElevationRaster::decode(&fixture(true, true, 9002, 1, false)).is_err());
        assert!(ElevationRaster::decode(&fixture(true, true, 9001, 5, false)).is_err());
        let mut truncated = fixture(true, false, 9001, 1, false);
        truncated.pop();
        assert!(ElevationRaster::decode(&truncated).is_err());
    }

    #[test]
    fn reads_independently_encoded_compression_and_predictors() {
        let fixtures: &[(&[u8], bool)] = &[
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p2-le-strip.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p2-be-strip.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p2-le-tile.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p2-be-tile.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p3-le-strip.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p3-be-strip.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p3-le-tile.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-lzw-p3-be-tile.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p2-le-strip.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p2-be-strip.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p2-le-tile.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p2-be-tile.tif"),
                false,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p3-le-strip.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p3-be-strip.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p3-le-tile.tif"),
                true,
            ),
            (
                include_bytes!("../../../examples/assets/elevation-deflate-p3-be-tile.tif"),
                true,
            ),
        ];
        for &(bytes, floating) in fixtures {
            let raster = ElevationRaster::decode(bytes).unwrap();
            assert_eq!(raster.dimensions(), (16, 16));
            for (i, &sample) in raster.samples().iter().enumerate() {
                let expected = if floating {
                    i as f32 * 0.125 - 3.25
                } else {
                    i as f32
                };
                assert_eq!(sample, expected);
            }
            assert!(ElevationRaster::decode(&bytes[..bytes.len() - 5]).is_err());
        }
    }

    #[test]
    fn lzw_dictionary_grows_and_resets() {
        let bytes = include_bytes!("../../../examples/assets/elevation-lzw-dictionary.tif");
        let raster = ElevationRaster::decode(bytes).unwrap();
        assert_eq!(raster.dimensions(), (128, 128));
        for (i, &sample) in raster.samples().iter().enumerate() {
            let i = i as u64;
            assert_eq!(sample, ((i * 7919 + i * i * 17) % 9000) as f32);
        }
        assert!(ElevationRaster::decode(&bytes[..bytes.len() - 10]).is_err());
    }
}
