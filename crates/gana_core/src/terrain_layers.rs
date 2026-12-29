//! Embedded color layers and their preview texture.
use super::{Texture, TERRAIN_LAYER_COLORS};
use std::{fmt::Write, sync::Arc};

pub(super) const MAX_SIDE: u32 = super::MAX_TERRAIN_LAYER_SIDE;
pub(super) const PREVIEW_SIDE: usize = 256;
type Layers = [Option<Arc<Texture>>; 4];

pub(super) fn encode(layers: &Layers, tag: &str, out: &mut String) -> Result<(), String> {
    let count = layers.iter().flatten().count();
    if count == 0 {
        return Ok(());
    }
    write!(out, " {tag} {count}").map_err(|e| e.to_string())?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (slot, texture) in layers.iter().enumerate() {
        if let Some(texture) = texture {
            write!(out, " {slot} {} {} ", texture.width(), texture.height())
                .map_err(|e| e.to_string())?;
            for &b in texture.pixels() {
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 15) as usize] as char);
            }
        }
    }
    Ok(())
}

pub(super) fn decode<'a>(parts: &mut impl Iterator<Item = &'a str>) -> Result<Layers, String> {
    let fail = || "Invalid terrain layers".to_string();
    let count: usize = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
    if !(1..=4).contains(&count) {
        return Err(fail());
    }
    let mut layers: Layers = Default::default();
    for _ in 0..count {
        let slot: usize = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let w: u32 = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let h: u32 = parts.next().ok_or_else(fail)?.parse().map_err(|_| fail())?;
        let data = parts.next().ok_or_else(fail)?;
        if slot >= 4
            || layers[slot].is_some()
            || w == 0
            || h == 0
            || w > MAX_SIDE
            || h > MAX_SIDE
            || !data.is_ascii()
            || data.len() != w as usize * h as usize * 8
        {
            return Err(fail());
        }
        let pixels = data
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| fail())?, 16)
                    .map_err(|_| fail())
            })
            .collect::<Result<Vec<_>, _>>()?;
        layers[slot] = Some(Arc::new(Texture::new(w, h, pixels)?));
    }
    Ok(layers)
}

fn srgb_reference(linear: f32) -> u8 {
    let value = if linear <= 0.0031308 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1. / 2.4) - 0.055
    };
    (value.clamp(0., 1.) * 255.).round() as u8
}

fn srgb(linear: f32) -> u8 {
    // Find the first representable input for each quantized output. This keeps
    // the existing conversion's rounding while avoiding powf for each texel.
    struct Table {
        thresholds: [u32; 255],
        bins: [u8; 4096],
    }
    static TABLE: std::sync::OnceLock<Table> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let thresholds = std::array::from_fn(|i| {
            let target = (i + 1) as u8;
            let (mut lo, mut hi) = (0u32, 1.0f32.to_bits());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if srgb_reference(f32::from_bits(mid)) < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            lo
        });
        let bins = std::array::from_fn(|i| {
            let bits = (i as f32 / 4096.).to_bits();
            thresholds.partition_point(|&threshold| threshold <= bits) as u8
        });
        Table { thresholds, bins }
    });
    if linear.is_nan() || linear <= 0. {
        return 0;
    }
    if linear >= 1. {
        return 255;
    }
    let mut value = usize::from(table.bins[(linear * 4096.) as usize]);
    while value < 255 && table.thresholds[value] <= linear.to_bits() {
        value += 1;
    }
    value as u8
}

fn linear_table() -> &'static [f32; 256] {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LINEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let v = i as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

#[derive(Clone, Copy)]
struct SampleAxis {
    low: usize,
    high: usize,
    fraction: f32,
}

fn sample_axis(size: u32, tiles: u8) -> Vec<SampleAxis> {
    (0..PREVIEW_SIDE)
        .map(|i| {
            let u = i as f32 / (PREVIEW_SIDE - 1) as f32;
            let coordinate = u * f32::from(tiles) * size as f32 - 0.5;
            let floor = coordinate.floor();
            let low = floor as isize;
            SampleAxis {
                low: low.rem_euclid(size as isize) as usize,
                high: (low + 1).rem_euclid(size as isize) as usize,
                fraction: coordinate - floor,
            }
        })
        .collect()
}

/// Grid coordinates for interpolating paint weights into a preview texture.
pub(super) struct WeightSampler {
    width: usize,
    x: Vec<(usize, f32)>,
    z: Vec<(usize, f32)>,
}

impl WeightSampler {
    pub(super) fn new(width: usize, depth: usize) -> Self {
        let axis = |size: usize| {
            (0..PREVIEW_SIDE)
                .map(|i| {
                    let u = i as f32 / (PREVIEW_SIDE - 1) as f32;
                    let grid = u * (size - 1) as f32;
                    let index = (grid as usize).min(size - 2);
                    (index, grid - index as f32)
                })
                .collect()
        };
        Self {
            width,
            x: axis(width),
            z: axis(depth),
        }
    }

    pub(super) fn sample(&self, weights: Option<&[[u8; 4]]>, x: usize, z: usize) -> [f32; 4] {
        let (ix, tx) = self.x[x];
        let (iz, tz) = self.z[z];
        let corner =
            |dx: usize, dz: usize| super::terrain_weight(weights, (iz + dz) * self.width + ix + dx);
        let (a, b, c, d) = (corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1));
        std::array::from_fn(|layer| {
            let decode = |v: u8| f32::from(v) / 255.;
            (decode(a[layer]) * (1. - tx) + decode(b[layer]) * tx) * (1. - tz)
                + (decode(c[layer]) * (1. - tx) + decode(d[layer]) * tx) * tz
        })
    }
}

#[cfg(test)]
pub(super) fn reference_weights(
    weights: Option<&[[u8; 4]]>,
    (width, depth): (usize, usize),
    x: usize,
    z: usize,
) -> [f32; 4] {
    let u = x as f32 / (PREVIEW_SIDE - 1) as f32;
    let v = z as f32 / (PREVIEW_SIDE - 1) as f32;
    let gx = u * (width - 1) as f32;
    let gz = v * (depth - 1) as f32;
    let ix = (gx as usize).min(width - 2);
    let iz = (gz as usize).min(depth - 2);
    let tx = gx - ix as f32;
    let tz = gz - iz as f32;
    std::array::from_fn(|layer| {
        let weight = |dx: usize, dz: usize| {
            f32::from(super::terrain_weight(weights, (iz + dz) * width + ix + dx)[layer]) / 255.
        };
        (weight(0, 0) * (1. - tx) + weight(1, 0) * tx) * (1. - tz)
            + (weight(0, 1) * (1. - tx) + weight(1, 1) * tx) * tz
    })
}

pub(super) struct TextureSampler {
    texture: Arc<Texture>,
    x: Vec<SampleAxis>,
    z: Vec<SampleAxis>,
}

impl TextureSampler {
    pub(super) fn new(texture: &Arc<Texture>, tiles: u8) -> Self {
        Self {
            texture: texture.clone(),
            x: sample_axis(texture.width(), tiles),
            z: sample_axis(texture.height(), tiles),
        }
    }

    fn sample_with(&self, x: usize, z: usize, decode: impl Fn(u8) -> f32) -> [f32; 3] {
        std::array::from_fn(|c| self.sample_channel(x, z, c, &decode))
    }

    fn sample_channel(&self, x: usize, z: usize, c: usize, decode: &impl Fn(u8) -> f32) -> f32 {
        let (x, z) = (self.x[x], self.z[z]);
        let width = self.texture.width() as usize;
        let texel = |px: usize, pz: usize| decode(self.texture.pixels()[(pz * width + px) * 4 + c]);
        let (fx, fz) = (x.fraction, z.fraction);
        (texel(x.low, z.low) * (1. - fx) + texel(x.high, z.low) * fx) * (1. - fz)
            + (texel(x.low, z.high) * (1. - fx) + texel(x.high, z.high) * fx) * fz
    }

    pub(super) fn sample_data(&self, x: usize, z: usize) -> [f32; 3] {
        self.sample_with(x, z, |byte| f32::from(byte) / 255.)
    }

    pub(super) fn sample_data_red(&self, x: usize, z: usize) -> f32 {
        self.sample_channel(x, z, 0, &(|byte| f32::from(byte) / 255.))
    }

    fn sample_color(&self, x: usize, z: usize, linear: &[f32; 256]) -> [f32; 3] {
        self.sample_with(x, z, |byte| linear[byte as usize])
    }
}

/// Sampling coordinates are shared across all steps of a color bake.
pub(super) struct LayerColorBake {
    layers: [Option<TextureSampler>; 4],
}

impl LayerColorBake {
    pub(super) fn new(layers: &Layers, tiles: u8) -> Self {
        Self {
            layers: std::array::from_fn(|i| {
                layers[i]
                    .as_ref()
                    .map(|texture| TextureSampler::new(texture, tiles))
            }),
        }
    }

    pub(super) fn bake_rows(
        &self,
        weights: Option<&[[u8; 4]]>,
        sampler: &WeightSampler,
        rows: std::ops::Range<usize>,
        pixels: &mut Vec<u8>,
    ) {
        let linear = linear_table();
        for z in rows {
            for x in 0..PREVIEW_SIDE {
                let blends = sampler.sample(weights, x, z);
                let mut color = [0.; 3];
                for (layer, blend) in blends.into_iter().enumerate() {
                    if blend == 0. {
                        continue;
                    }
                    let sample = self.layers[layer]
                        .as_ref()
                        .map_or(TERRAIN_LAYER_COLORS[layer], |sampler| {
                            sampler.sample_color(x, z, linear)
                        });
                    for c in 0..3 {
                        color[c] += sample[c] * blend;
                    }
                }
                pixels.extend(color.map(srgb));
                pixels.push(255);
            }
        }
    }
}

/// Original sampling path retained for equivalence tests and benchmarks.
#[cfg(test)]
fn bake_rows_reference(
    layers: &Layers,
    weights: Option<&[[u8; 4]]>,
    width: usize,
    depth: usize,
    tiles: u8,
    rows: std::ops::Range<usize>,
    pixels: &mut Vec<u8>,
) {
    let linear = linear_table();
    for z in rows {
        for x in 0..PREVIEW_SIDE {
            let u = x as f32 / (PREVIEW_SIDE - 1) as f32;
            let v = z as f32 / (PREVIEW_SIDE - 1) as f32;
            let gx = u * (width - 1) as f32;
            let gz = v * (depth - 1) as f32;
            let ix = (gx as usize).min(width - 2);
            let iz = (gz as usize).min(depth - 2);
            let tx = gx - ix as f32;
            let tz = gz - iz as f32;
            let mut color = [0.; 3];
            for layer in 0..4 {
                let weight = |dx: usize, dz: usize| {
                    f32::from(super::terrain_weight(weights, (iz + dz) * width + ix + dx)[layer])
                        / 255.
                };
                let blend = (weight(0, 0) * (1. - tx) + weight(1, 0) * tx) * (1. - tz)
                    + (weight(0, 1) * (1. - tx) + weight(1, 1) * tx) * tz;
                if blend == 0. {
                    continue;
                }
                let sample = if let Some(texture) = &layers[layer] {
                    let w = texture.width() as usize;
                    let h = texture.height() as usize;
                    let sx = u * f32::from(tiles) * w as f32 - 0.5;
                    let sz = v * f32::from(tiles) * h as f32 - 0.5;
                    let bx = sx.floor() as isize;
                    let bz = sz.floor() as isize;
                    let fx = sx - sx.floor();
                    let fz = sz - sz.floor();
                    let texel = |dx: isize, dz: isize, c: usize| {
                        let px = (bx + dx).rem_euclid(w as isize) as usize;
                        let pz = (bz + dz).rem_euclid(h as isize) as usize;
                        linear[texture.pixels()[(pz * w + px) * 4 + c] as usize]
                    };
                    std::array::from_fn(|c| {
                        (texel(0, 0, c) * (1. - fx) + texel(1, 0, c) * fx) * (1. - fz)
                            + (texel(0, 1, c) * (1. - fx) + texel(1, 1, c) * fx) * fz
                    })
                } else {
                    TERRAIN_LAYER_COLORS[layer]
                };
                for c in 0..3 {
                    color[c] += sample[c] * blend;
                }
            }
            pixels.extend(color.map(srgb));
            pixels.push(255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_sampler_matches_reference_bits() {
        for (width, depth) in [(2, 2), (7, 5), (257, 129), (1025, 3)] {
            let weights: Vec<_> = (0..width * depth)
                .map(|i| {
                    let a = (i % 256) as u8;
                    [a, 255 - a, 0, 0]
                })
                .collect();
            let sampler = WeightSampler::new(width, depth);
            for source in [None, Some(weights.as_slice())] {
                for z in (0..PREVIEW_SIDE).step_by(7) {
                    for x in (0..PREVIEW_SIDE).step_by(5) {
                        assert_eq!(
                            sampler.sample(source, x, z).map(f32::to_bits),
                            reference_weights(source, (width, depth), x, z).map(f32::to_bits),
                        );
                    }
                }
            }
        }
    }

    fn test_layers() -> Layers {
        let sizes = [(3, 7), (1, 5), (8, 2)];
        let mut layers: Layers = Default::default();
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            let pixels = (0..w * h * 4)
                .map(|n| ((n * 37 + i as u32 * 17) % 256) as u8)
                .collect();
            layers[i] = Some(Arc::new(Texture::new(w, h, pixels).unwrap()));
        }
        layers
    }

    #[test]
    fn cached_sampling_matches_reference_with_partial_rows() {
        let layers = test_layers();
        let weights: Vec<_> = (0..35).map(|i| [i * 3, 75, 75, 105 - i * 3]).collect();
        for tiles in [1, 4, 16] {
            let mut reference = Vec::new();
            bake_rows_reference(
                &layers,
                Some(&weights),
                7,
                5,
                tiles,
                0..PREVIEW_SIDE,
                &mut reference,
            );
            let sampler = LayerColorBake::new(&layers, tiles);
            let weight_sampler = WeightSampler::new(7, 5);
            let mut actual = Vec::new();
            for start in (0..PREVIEW_SIDE).step_by(13) {
                sampler.bake_rows(
                    Some(&weights),
                    &weight_sampler,
                    start..(start + 13).min(PREVIEW_SIDE),
                    &mut actual,
                );
            }
            assert_eq!(actual, reference);
        }
    }

    #[test]
    #[ignore = "manual textured terrain color bake timing"]
    fn benchmark_cached_layer_sampling() {
        use std::time::Instant;
        let layers = test_layers();
        let weights = vec![[80, 70, 65, 40]; 64 * 64];
        let start = Instant::now();
        let mut reference = Vec::new();
        bake_rows_reference(
            &layers,
            Some(&weights),
            64,
            64,
            4,
            0..PREVIEW_SIDE,
            &mut reference,
        );
        let full = start.elapsed();
        let start = Instant::now();
        let sampler = LayerColorBake::new(&layers, 4);
        let weight_sampler = WeightSampler::new(64, 64);
        let mut actual = Vec::new();
        sampler.bake_rows(
            Some(&weights),
            &weight_sampler,
            0..PREVIEW_SIDE,
            &mut actual,
        );
        let cached = start.elapsed();
        assert_eq!(actual, reference);
        eprintln!("256 by 256 layered color bake, debug assertions {}: reference {full:?}, cached including setup {cached:?}", cfg!(debug_assertions));
    }

    #[test]
    fn quantized_srgb_matches_reference_at_every_transition() {
        for target in 1..=255u8 {
            let (mut lo, mut hi) = (0u32, 1.0f32.to_bits());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if srgb_reference(f32::from_bits(mid)) < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            for bits in lo.saturating_sub(3)..=lo + 3 {
                let value = f32::from_bits(bits);
                assert_eq!(srgb(value), srgb_reference(value), "{value}");
            }
        }
        let mut bits = 42u32;
        for _ in 0..100_000 {
            bits = bits.wrapping_mul(1664525).wrapping_add(1013904223);
            let value = f32::from_bits(bits);
            assert_eq!(srgb(value), srgb_reference(value));
        }
    }

    #[test]
    #[ignore = "manual terrain color quantization timing"]
    fn benchmark_srgb_quantization() {
        use std::{hint::black_box, time::Instant};
        let values: Vec<_> = (0..256 * 256 * 3)
            .map(|i| ((i * 7919 % 65521) as f32) / 65520.)
            .collect();
        black_box(srgb(0.5));
        let start = Instant::now();
        let reference: Vec<_> = values.iter().copied().map(srgb_reference).collect();
        let direct = start.elapsed();
        let start = Instant::now();
        let cached: Vec<_> = values.iter().copied().map(srgb).collect();
        let elapsed = start.elapsed();
        assert_eq!(reference, cached);
        eprintln!(
            "196608 terrain color channels, debug assertions {}: direct {direct:?}, threshold lookup {elapsed:?}",
            cfg!(debug_assertions)
        );
    }
}
