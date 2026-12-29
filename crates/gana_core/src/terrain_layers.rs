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

/// Append selected rows of a preview with repeating source images.
pub(super) fn bake_rows(
    layers: &Layers,
    weights: Option<&[[u8; 4]]>,
    width: usize,
    depth: usize,
    tiles: u8,
    rows: std::ops::Range<usize>,
    pixels: &mut Vec<u8>,
) {
    static LINEAR: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let linear = LINEAR.get_or_init(|| {
        std::array::from_fn(|i| {
            let v = i as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
    });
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
