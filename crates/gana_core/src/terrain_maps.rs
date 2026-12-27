//! Linear material data baked with the same paint weights as terrain color.
use super::Texture;
use std::sync::Arc;

pub(super) type Maps = [Option<Arc<Texture>>; 4];

fn sample(texture: &Texture, u: f32, v: f32, tiles: u8) -> [f32; 3] {
    let w = texture.width() as isize;
    let h = texture.height() as isize;
    let x = u * f32::from(tiles) * w as f32 - 0.5;
    let z = v * f32::from(tiles) * h as f32 - 0.5;
    let (ix, iz) = (x.floor() as isize, z.floor() as isize);
    let (fx, fz) = (x - x.floor(), z - z.floor());
    let texel = |dx: isize, dz: isize, c: usize| {
        let px = (ix + dx).rem_euclid(w) as usize;
        let pz = (iz + dz).rem_euclid(h) as usize;
        f32::from(texture.pixels()[(pz * w as usize + px) * 4 + c]) / 255.
    };
    std::array::from_fn(|c| {
        (texel(0, 0, c) * (1. - fx) + texel(1, 0, c) * fx) * (1. - fz)
            + (texel(0, 1, c) * (1. - fx) + texel(1, 1, c) * fx) * fz
    })
}

pub(super) fn bake_rows(
    maps: &Maps,
    weights: Option<&[[u8; 4]]>,
    (width, depth): (usize, usize),
    tiles: u8,
    normals: bool,
    rows: std::ops::Range<usize>,
    pixels: &mut Vec<u8>,
) {
    const SIDE: usize = super::layers::PREVIEW_SIDE;
    for z in rows {
        for x in 0..SIDE {
            let (u, v) = (x as f32 / (SIDE - 1) as f32, z as f32 / (SIDE - 1) as f32);
            let (gx, gz) = (u * (width - 1) as f32, v * (depth - 1) as f32);
            let (ix, iz) = ((gx as usize).min(width - 2), (gz as usize).min(depth - 2));
            let (tx, tz) = (gx - ix as f32, gz - iz as f32);
            let mut result = [0.; 3];
            for (layer, map) in maps.iter().enumerate() {
                let weight = |dx: usize, dz: usize| {
                    f32::from(super::terrain_weight(weights, (iz + dz) * width + ix + dx)[layer])
                        / 255.
                };
                let blend = (weight(0, 0) * (1. - tx) + weight(1, 0) * tx) * (1. - tz)
                    + (weight(0, 1) * (1. - tx) + weight(1, 1) * tx) * tz;
                if blend == 0. {
                    continue;
                }
                let sample = map.as_ref().map_or(
                    if normals {
                        [128. / 255., 128. / 255., 1.]
                    } else {
                        [0.7; 3]
                    },
                    |texture| sample(texture, u, v, tiles),
                );
                if normals {
                    for c in 0..3 {
                        result[c] += ((sample[c] * 255. - 128.) / 127.).clamp(-1., 1.) * blend;
                    }
                } else {
                    result[1] += sample[0] * blend;
                }
            }
            if normals {
                let length = result.iter().map(|v| v * v).sum::<f32>().sqrt();
                let n = if length > 0.0001 {
                    result.map(|v| v / length)
                } else {
                    [0., 0., 1.]
                };
                pixels.extend(n.map(|v| (v * 127. + 128.).round().clamp(0., 255.) as u8));
                pixels.push(255);
            } else {
                // Match the renderer's packed metallic-roughness convention.
                pixels.extend([255, (result[1].clamp(0., 1.) * 255.).round() as u8, 0, 255]);
            }
        }
    }
}
