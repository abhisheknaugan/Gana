use gana_core::{HeightField, TerrainNoise, Texture};

fn texture(kind: usize, map: usize) -> Result<Texture, String> {
    const N: usize = 128;
    // Periodic value noise keeps the material seamless at the texture boundary.
    let wave = |x: f32, y: f32| {
        let noise = |frequency: i32, seed: u32| {
            let px = x / N as f32 * frequency as f32;
            let py = y / N as f32 * frequency as f32;
            let ix = px.floor() as i32;
            let iy = py.floor() as i32;
            let smooth = |t: f32| t * t * (3. - 2. * t);
            let fx = smooth(px - px.floor());
            let fy = smooth(py - py.floor());
            let hash = |x: i32, y: i32| {
                let mut h = (x.rem_euclid(frequency) as u32).wrapping_mul(0x9e3779b9)
                    ^ (y.rem_euclid(frequency) as u32).wrapping_mul(0x85ebca6b)
                    ^ seed;
                h ^= h >> 16;
                h = h.wrapping_mul(0x7feb352d);
                h ^= h >> 15;
                h as f32 / u32::MAX as f32
            };
            let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
            mix(
                mix(hash(ix, iy), hash(ix + 1, iy), fx),
                mix(hash(ix, iy + 1), hash(ix + 1, iy + 1), fx),
                fy,
            ) * 2.
                - 1.
        };
        noise(4, 13) * 0.30
            + noise(12, 37) * 0.25
            + noise(32, 71) * 0.23
            + noise(64, 97) * 0.15
            + noise(128, 131) * 0.20
    };
    let mut pixels = Vec::with_capacity(N * N * 4);
    for y in 0..N {
        for x in 0..N {
            let (x, y) = (x as f32, y as f32);
            let n = wave(x, y);
            let pixel = match map {
                1 => {
                    let dx = (wave(x + 1., y) - wave(x - 1., y)) * 0.20;
                    let dy = (wave(x, y + 1.) - wave(x, y - 1.)) * 0.20;
                    let len = (dx * dx + dy * dy + 1.).sqrt();
                    [
                        (-dx / len * 127. + 127.5) as u8,
                        (-dy / len * 127. + 127.5) as u8,
                        (127. / len + 127.5) as u8,
                    ]
                }
                2 => {
                    let r = (220. + n * 28.).clamp(0., 255.) as u8;
                    [r; 3]
                }
                _ => {
                    let base: [f32; 3] = match kind {
                        1 => [95., 125., 65.],
                        2 => [114., 84., 58.],
                        _ => [122., 115., 99.],
                    };
                    base.map(|c| (c * (1. + n * 0.55)).clamp(0., 255.) as u8)
                }
            };
            pixels.extend(pixel);
            pixels.push(255);
        }
    }
    Texture::new(N as u32, N as u32, pixels)
}

/// The editable, deterministic landscape shown in a new interactive session.
pub fn landscape() -> Result<HeightField, String> {
    let mut field = HeightField::flat(129, 129, 1.5, 0.)?;
    field.generate_noise(TerrainNoise {
        seed: 43,
        amplitude: 13.,
        wavelength: 75.,
        octaves: 5,
        persistence: 0.48,
    })?;
    // Paint editable patches using the existing terrain brush API.
    for (center, radius, strength, layer) in [
        ([-52., -38.], 38., 0.95, 3),
        ([48., -58.], 32., 0.9, 3),
        ([-18., 20.], 23., 0.85, 2),
        ([53., 15.], 20., 0.75, 2),
        ([-70., 53.], 28., 0.8, 3),
    ] {
        field.paint(center, radius, strength, layer)?;
    }
    for kind in 0..=3 {
        let palette = if kind == 0 { 1 } else { kind };
        field.set_layer_texture(kind, Some(texture(palette, 0)?))?;
        field.set_normal_layer(kind, Some(texture(palette, 1)?))?;
        field.set_roughness_layer(kind, Some(texture(palette, 2)?))?;
    }
    field.set_layer_tiles(8)?;
    Ok(field)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn landscape_is_repeatable_and_editable() {
        let a = landscape().unwrap();
        assert_eq!(a, landscape().unwrap());
        assert!(a.paint_weights().unwrap().iter().all(|w| w
            .iter()
            .map(|&v| u16::from(v))
            .sum::<u16>()
            == 255));
        assert!(a.layer_texture(1).is_some() && a.normal_layer(3).is_some());
        assert!(a.heights().windows(2).any(|v| v[0] != v[1]));
    }
}
