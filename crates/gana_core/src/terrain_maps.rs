//! Linear material data baked with the same paint weights as terrain color.
use super::Texture;
use std::sync::Arc;

pub(super) type Maps = [Option<Arc<Texture>>; 4];

#[cfg(test)]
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

pub(super) struct MapBake {
    maps: [Option<super::layers::TextureSampler>; 4],
}

impl MapBake {
    pub(super) fn new(maps: &Maps, tiles: u8) -> Self {
        Self {
            maps: std::array::from_fn(|i| {
                maps[i]
                    .as_ref()
                    .map(|texture| super::layers::TextureSampler::new(texture, tiles))
            }),
        }
    }

    pub(super) fn bake_rows(
        &self,
        weights: Option<&[[u8; 4]]>,
        sampler: &super::layers::WeightSampler,
        normals: bool,
        rows: std::ops::Range<usize>,
        pixels: &mut Vec<u8>,
    ) {
        bake_rows_with(
            |x, z| sampler.sample(weights, x, z),
            normals,
            rows,
            pixels,
            |layer, x, z| {
                self.maps[layer].as_ref().map(|map| {
                    if normals {
                        map.sample_data(x, z)
                    } else {
                        [map.sample_data_red(x, z), 0., 0.]
                    }
                })
            },
        );
    }
}

fn bake_rows_with(
    blends: impl Fn(usize, usize) -> [f32; 4],
    normals: bool,
    rows: std::ops::Range<usize>,
    pixels: &mut Vec<u8>,
    sample: impl Fn(usize, usize, usize) -> Option<[f32; 3]>,
) {
    const SIDE: usize = super::layers::PREVIEW_SIDE;
    for z in rows {
        for x in 0..SIDE {
            let blends = blends(x, z);
            let mut result = [0.; 3];
            for (layer, blend) in blends.into_iter().enumerate() {
                if blend == 0. {
                    continue;
                }
                let sample = sample(layer, x, z).unwrap_or(if normals {
                    [128. / 255., 128. / 255., 1.]
                } else {
                    [0.7; 3]
                });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "manual roughness channel sampling timing"]
    fn benchmark_roughness_channel_sampling() {
        use std::time::Instant;
        let maps: Maps = std::array::from_fn(|layer| {
            let pixels = (0..128 * 256 * 4)
                .map(|i| ((i * 31 + layer * 17) % 256) as u8)
                .collect();
            Some(Arc::new(Texture::new(128, 256, pixels).unwrap()))
        });
        let weights = vec![[80, 70, 65, 40]; 64 * 64];
        let side = super::super::layers::PREVIEW_SIDE;
        let grid = super::super::layers::WeightSampler::new(64, 64);
        let sampler = MapBake::new(&maps, 4);
        let start = Instant::now();
        let mut expected = Vec::new();
        bake_rows_with(
            |x, z| grid.sample(Some(&weights), x, z),
            false,
            0..side,
            &mut expected,
            |layer, x, z| {
                sampler.maps[layer]
                    .as_ref()
                    .map(|map| map.sample_data(x, z))
            },
        );
        let all_channels = start.elapsed();
        let start = Instant::now();
        let mut actual = Vec::new();
        sampler.bake_rows(Some(&weights), &grid, false, 0..side, &mut actual);
        let red_only = start.elapsed();
        assert_eq!(actual, expected);
        eprintln!("256 by 256 roughness bake, debug assertions {}: all channels {all_channels:?}, red only {red_only:?}", cfg!(debug_assertions));
    }

    #[test]
    #[ignore = "manual terrain data map bake timing"]
    fn benchmark_cached_data_sampling() {
        use std::time::Instant;
        let maps: Maps = std::array::from_fn(|layer| {
            let pixels = (0..128 * 256 * 4)
                .map(|i| ((i * 31 + layer * 17) % 256) as u8)
                .collect();
            Some(Arc::new(Texture::new(128, 256, pixels).unwrap()))
        });
        let weights = vec![[80, 70, 65, 40]; 64 * 64];
        let side = super::super::layers::PREVIEW_SIDE;
        let start = Instant::now();
        let mut expected = Vec::new();
        bake_rows_with(
            |x, z| super::super::layers::reference_weights(Some(&weights), (64, 64), x, z),
            true,
            0..side,
            &mut expected,
            |layer, x, z| {
                maps[layer].as_ref().map(|texture| {
                    sample(
                        texture,
                        x as f32 / (side - 1) as f32,
                        z as f32 / (side - 1) as f32,
                        4,
                    )
                })
            },
        );
        let reference = start.elapsed();
        let start = Instant::now();
        let sampler = MapBake::new(&maps, 4);
        let mut actual = Vec::new();
        let weight_sampler = super::super::layers::WeightSampler::new(64, 64);
        sampler.bake_rows(Some(&weights), &weight_sampler, true, 0..side, &mut actual);
        let cached = start.elapsed();
        assert_eq!(actual, expected);
        eprintln!("256 by 256 normal bake, debug assertions {}: reference {reference:?}, cached including setup {cached:?}", cfg!(debug_assertions));
    }

    #[test]
    fn cached_maps_match_reference_sampling() {
        let mut maps: Maps = Default::default();
        for (i, (w, h)) in [(3, 7), (1, 4), (8, 2)].into_iter().enumerate() {
            let pixels = (0..w * h * 4)
                .map(|n| ((n * 31 + i as u32 * 19) % 256) as u8)
                .collect();
            maps[i] = Some(Arc::new(Texture::new(w, h, pixels).unwrap()));
        }
        let weights: Vec<_> = (0..35).map(|i| [i * 3, 75, 75, 105 - i * 3]).collect();
        for tiles in [1, 4, 16] {
            for normals in [false, true] {
                let mut expected = Vec::new();
                bake_rows_with(
                    |x, z| super::super::layers::reference_weights(Some(&weights), (7, 5), x, z),
                    normals,
                    0..super::super::layers::PREVIEW_SIDE,
                    &mut expected,
                    |layer, x, z| {
                        let side = super::super::layers::PREVIEW_SIDE;
                        maps[layer].as_ref().map(|texture| {
                            sample(
                                texture,
                                x as f32 / (side - 1) as f32,
                                z as f32 / (side - 1) as f32,
                                tiles,
                            )
                        })
                    },
                );
                let sampler = MapBake::new(&maps, tiles);
                let weight_sampler = super::super::layers::WeightSampler::new(7, 5);
                let mut actual = Vec::new();
                let side = super::super::layers::PREVIEW_SIDE;
                for start in (0..side).step_by(17) {
                    sampler.bake_rows(
                        Some(&weights),
                        &weight_sampler,
                        normals,
                        start..(start + 17).min(side),
                        &mut actual,
                    );
                }
                assert_eq!(actual, expected);
            }
        }
    }
}
