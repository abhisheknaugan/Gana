use gana_core::{Texture, MAX_TEXTURE_SIDE};
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;

fn be32(b: &[u8]) -> Result<u32, String> {
    Ok(u32::from_be_bytes(
        b.try_into().map_err(|_| "Truncated PNG")?,
    ))
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a, b, c) = (i32::from(a), i32::from(b), i32::from(c));
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

/// Decode non-interlaced, 8-bit PNG images into bounded RGBA8 storage.
pub fn decode(bytes: &[u8]) -> Result<Texture, String> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("PNG file exceeds the 8 MB limit".into());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Expected a PNG image".into());
    }
    let mut pos = 8usize;
    let mut header = None;
    let mut compressed = Vec::new();
    let mut palette = Vec::new();
    let mut transparency = Vec::new();
    let mut ended = false;
    while pos < bytes.len() {
        let len = be32(bytes.get(pos..pos + 4).ok_or("Truncated PNG chunk")?)? as usize;
        let end = pos
            .checked_add(12)
            .and_then(|n| n.checked_add(len))
            .ok_or("PNG chunk overflow")?;
        let chunk = bytes.get(pos + 4..end - 4).ok_or("Truncated PNG chunk")?;
        let checksum = be32(bytes.get(end - 4..end).ok_or("Truncated PNG checksum")?)?;
        if crc32(chunk) != checksum {
            return Err("Invalid PNG checksum".into());
        }
        let (kind, data) = chunk.split_at(4);
        if header.is_none() && kind != b"IHDR" {
            return Err("Missing PNG header".into());
        }
        match kind {
            b"IHDR" => {
                if header.is_some() || data.len() != 13 {
                    return Err("Invalid PNG header".into());
                }
                let w = be32(&data[..4])?;
                let h = be32(&data[4..8])?;
                if w == 0 || h == 0 || w > MAX_TEXTURE_SIDE || h > MAX_TEXTURE_SIDE {
                    return Err("PNG dimensions exceed the 1024 pixel limit".into());
                }
                let channels = match data[9] {
                    0 | 3 => 1,
                    2 => 3,
                    4 => 2,
                    6 => 4,
                    _ => return Err("Unsupported PNG color type".into()),
                };
                if data[8] != 8 || data[10..13] != [0, 0, 0] {
                    return Err("Only non-interlaced 8-bit PNG images are supported".into());
                }
                header = Some((w, h, data[9], channels));
            }
            b"PLTE" => {
                if !palette.is_empty() || data.is_empty() || data.len() > 768 || data.len() % 3 != 0
                {
                    return Err("Invalid PNG palette".into());
                }
                palette.extend_from_slice(data);
            }
            b"tRNS" => {
                if !transparency.is_empty() {
                    return Err("Duplicate PNG transparency".into());
                }
                transparency.extend_from_slice(data);
            }
            b"IDAT" => {
                if compressed
                    .len()
                    .checked_add(data.len())
                    .ok_or("PNG size overflow")?
                    > 8 * 1024 * 1024
                {
                    return Err("PNG compressed data exceeds the limit".into());
                }
                compressed.extend_from_slice(data);
            }
            b"IEND" => {
                if !data.is_empty() || end != bytes.len() {
                    return Err("Invalid PNG end".into());
                }
                ended = true;
                break;
            }
            _ if kind[0] & 32 == 0 => return Err("Unsupported critical PNG chunk".into()),
            _ => {}
        }
        pos = end;
    }
    let (w, h, color, channels) = header.ok_or("Missing PNG header")?;
    if !ended || compressed.is_empty() {
        return Err("Incomplete PNG image".into());
    }
    if color == 3 && palette.is_empty() {
        return Err("Missing PNG palette".into());
    }
    if !transparency.is_empty()
        && !match color {
            0 => transparency.len() == 2,
            2 => transparency.len() == 6,
            3 => transparency.len() <= palette.len() / 3,
            _ => false,
        }
    {
        return Err("Invalid PNG transparency".into());
    }
    let row = w as usize * channels;
    let expected = (row + 1) * h as usize;
    let raw = decompress_to_vec_zlib_with_limit(&compressed, expected)
        .map_err(|_| "Invalid or oversized PNG compressed data")?;
    if raw.len() != expected {
        return Err("Invalid PNG scanline length".into());
    }
    let mut scan = vec![0u8; row * h as usize];
    for y in 0..h as usize {
        let filter = raw[y * (row + 1)];
        if filter > 4 {
            return Err("Invalid PNG filter".into());
        }
        for x in 0..row {
            let i = y * row + x;
            let a = if x >= channels { scan[i - channels] } else { 0 };
            let b = if y > 0 { scan[i - row] } else { 0 };
            let c = if y > 0 && x >= channels {
                scan[i - row - channels]
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => paeth(a, b, c),
            };
            scan[i] = raw[y * (row + 1) + 1 + x].wrapping_add(predictor);
        }
    }
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for p in scan.chunks_exact(channels) {
        let rgba = match color {
            0 => [
                p[0],
                p[0],
                p[0],
                if transparency == [0, p[0]] { 0 } else { 255 },
            ],
            2 => [
                p[0],
                p[1],
                p[2],
                if transparency == [0, p[0], 0, p[1], 0, p[2]] {
                    0
                } else {
                    255
                },
            ],
            3 => {
                let i = p[0] as usize;
                let rgb = palette
                    .get(i * 3..i * 3 + 3)
                    .ok_or("PNG palette index out of range")?;
                [
                    rgb[0],
                    rgb[1],
                    rgb[2],
                    transparency.get(i).copied().unwrap_or(255),
                ]
            }
            4 => [p[0], p[0], p[0], p[1]],
            _ => [p[0], p[1], p[2], p[3]],
        };
        pixels.extend_from_slice(&rgba);
    }
    Texture::new(w, h, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        out.extend(crc32(&out[start..]).to_be_bytes());
    }
    #[test]
    fn terrain_png_import_checks_layer_dimensions() {
        let path =
            std::env::temp_dir().join(format!("gana-terrain-png-{}.png", std::process::id()));
        for width in [2u32, 257] {
            let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut header = Vec::new();
            header.extend(width.to_be_bytes());
            header.extend(1u32.to_be_bytes());
            header.extend([8, 2, 0, 0, 0]);
            chunk(&mut image, b"IHDR", &header);
            let mut row = vec![0];
            row.extend(vec![50; width as usize * 3]);
            chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&row, 6));
            chunk(&mut image, b"IEND", &[]);
            std::fs::write(&path, image).unwrap();
            let result = crate::import_terrain_texture(&path);
            assert_eq!(result.is_ok(), width == 2);
            assert_eq!(crate::import_png_texture(&path).unwrap().width(), width);
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn decodes_all_scanline_filters_and_rejects_corruption() {
        let rows = [[12u8, 30, 80, 90, 4, 120]; 5];
        let mut filtered = Vec::new();
        for y in 0..5 {
            filtered.push(y as u8);
            for x in 0..6 {
                let a = if x >= 3 { rows[y][x - 3] } else { 0 };
                let b = if y > 0 { rows[y - 1][x] } else { 0 };
                let c = if y > 0 && x >= 3 {
                    rows[y - 1][x - 3]
                } else {
                    0
                };
                let p = match y {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => paeth(a, b, c),
                };
                filtered.push(rows[y][x].wrapping_sub(p));
            }
        }
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(
            &mut image,
            b"IHDR",
            &[0, 0, 0, 2, 0, 0, 0, 5, 8, 2, 0, 0, 0],
        );
        chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&filtered, 6));
        chunk(&mut image, b"IEND", &[]);
        let texture = decode(&image).unwrap();
        assert_eq!(&texture.pixels()[..8], &[12, 30, 80, 255, 90, 4, 120, 255]);
        for row in texture.pixels().as_chunks::<8>().0 {
            assert_eq!(row, &texture.pixels()[..8]);
        }
        image[20] ^= 1;
        assert!(decode(&image).is_err());
    }
}
