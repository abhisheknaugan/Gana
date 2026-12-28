use gana_core::{Texture, MAX_TEXTURE_SIDE};
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;

fn be32(b: &[u8]) -> Result<u32, String> {
    Ok(u32::from_be_bytes(
        b.try_into().map_err(|_| "Truncated PNG")?,
    ))
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = crc_table();
    let mut crc = !0u32;
    for &b in bytes {
        crc = (crc >> 8) ^ TABLE[((crc ^ u32::from(b)) & 255) as usize];
    }
    !crc
}

/// Encode a validated RGBA8 texture as a non-interlaced PNG.
pub(super) fn encode(texture: &Texture) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let checksum = crc32(&out[start..]);
        out.extend_from_slice(&checksum.to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&texture.width().to_be_bytes());
    header.extend_from_slice(&texture.height().to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let row = texture.width() as usize * 4;
    let mut scanlines = Vec::with_capacity(texture.pixels().len() + texture.height() as usize);
    for pixels in texture.pixels().chunks_exact(row) {
        scanlines.push(0);
        scanlines.extend_from_slice(pixels);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&scanlines, 6);
    for part in compressed.chunks(1024 * 1024) {
        chunk(&mut out, b"IDAT", part);
    }
    chunk(&mut out, b"IEND", &[]);
    out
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

fn unfilter(raw: &[u8], row: usize, height: usize, stride: usize) -> Result<Vec<u8>, String> {
    if raw.len() != (row + 1) * height {
        return Err("Invalid PNG scanline length".into());
    }
    let mut scan = vec![0u8; row * height];
    for y in 0..height {
        let filter = raw[y * (row + 1)];
        if filter > 4 {
            return Err("Invalid PNG filter".into());
        }
        if filter == 0 {
            scan[y * row..(y + 1) * row]
                .copy_from_slice(&raw[y * (row + 1) + 1..(y + 1) * (row + 1)]);
            continue;
        }
        for x in 0..row {
            let i = y * row + x;
            let a = if x >= stride { scan[i - stride] } else { 0 };
            let b = if y > 0 { scan[i - row] } else { 0 };
            let c = if y > 0 && x >= stride {
                scan[i - row - stride]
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
    Ok(scan)
}

struct PngScan {
    w: u32,
    h: u32,
    color: u8,
    channels: usize,
    depth: u8,
    scan: Vec<u8>,
    palette: Vec<u8>,
    transparency: Vec<u8>,
}

fn decode_scan(bytes: &[u8]) -> Result<PngScan, String> {
    decode_scan_with_limits(bytes, u32::MAX, usize::MAX, false)
}

fn decode_scan_with_limits(
    bytes: &[u8],
    max_side: u32,
    max_bytes: usize,
    grayscale_only: bool,
) -> Result<PngScan, String> {
    if bytes.len() > max_bytes {
        return Err(format!("PNG file exceeds the {max_bytes} byte limit"));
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
    let mut saw_palette = false;
    let mut saw_transparency = false;
    let mut saw_data = false;
    let mut data_finished = false;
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
        if !kind.iter().all(u8::is_ascii_alphabetic) || !kind[2].is_ascii_uppercase() {
            return Err("Invalid PNG chunk type".into());
        }
        if saw_data && kind != b"IDAT" {
            data_finished = true;
        }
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
                if w == 0 || h == 0 || w > max_side || h > max_side {
                    return Err(format!("PNG dimensions exceed the {max_side} pixel limit"));
                }
                // Bound all subsequent scanline and RGBA arithmetic before inflation.
                (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|n| n.checked_mul(8))
                    .and_then(|n| n.checked_add((h as usize).checked_mul(8)?))
                    .ok_or("PNG dimensions overflow")?;
                if grayscale_only && data[9] != 0 {
                    return Err("Heightmap PNG must be grayscale without transparency".into());
                }
                let channels = match data[9] {
                    0 | 3 => 1,
                    2 => 3,
                    4 => 2,
                    6 => 4,
                    _ => return Err("Unsupported PNG color type".into()),
                };
                let depth = data[8];
                let valid_depth = match data[9] {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => matches!(depth, 8 | 16),
                };
                if !valid_depth || data[10..12] != [0, 0] || data[12] > 1 {
                    return Err("Unsupported PNG bit depth or interlacing".into());
                }
                header = Some((
                    w,
                    h,
                    data[9],
                    (channels * usize::from(depth)).div_ceil(8),
                    depth,
                    data[12],
                ));
            }
            b"PLTE" => {
                if saw_palette
                    || saw_transparency
                    || saw_data
                    || data.is_empty()
                    || data.len() > 768
                    || data.len() % 3 != 0
                    || header.is_some_and(|(_, _, color, _, _, _)| matches!(color, 0 | 4))
                {
                    return Err("Invalid PNG palette".into());
                }
                saw_palette = true;
                palette.extend_from_slice(data);
            }
            b"tRNS" => {
                if grayscale_only {
                    return Err("Heightmap PNG must be grayscale without transparency".into());
                }
                if saw_transparency
                    || saw_data
                    || data.is_empty()
                    || header.is_some_and(|(_, _, color, _, _, _)| color == 3 && !saw_palette)
                {
                    return Err("Invalid PNG transparency order".into());
                }
                saw_transparency = true;
                transparency.extend_from_slice(data);
            }
            b"IDAT" => {
                if data_finished
                    || header.is_some_and(|(_, _, color, _, _, _)| color == 3 && !saw_palette)
                {
                    return Err("Invalid PNG image data order".into());
                }
                saw_data = true;
                if compressed
                    .len()
                    .checked_add(data.len())
                    .ok_or("PNG size overflow")?
                    > max_bytes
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
    let (w, h, color, channels, depth, interlace) = header.ok_or("Missing PNG header")?;
    if !ended || compressed.is_empty() {
        return Err("Incomplete PNG image".into());
    }
    if color == 3 && (palette.is_empty() || palette.len() / 3 > 1usize << depth) {
        return Err("Missing or oversized PNG palette".into());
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
    let row_size = |width: usize| {
        if depth < 8 {
            (width * usize::from(depth)).div_ceil(8)
        } else {
            width * channels
        }
    };
    // Adam7 passes contain pixels at the specified starts and strides.
    let passes: &[(usize, usize, usize, usize)] = if interlace == 0 {
        &[(0, 0, 1, 1)]
    } else {
        &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    };
    let pass_size =
        |extent: usize, start: usize, step: usize| extent.saturating_sub(start).div_ceil(step);
    let expected: usize = passes
        .iter()
        .map(|&(x, y, dx, dy)| {
            let pw = pass_size(w as usize, x, dx);
            let ph = pass_size(h as usize, y, dy);
            if pw == 0 || ph == 0 {
                0
            } else {
                (row_size(pw) + 1) * ph
            }
        })
        .sum();
    let raw = decompress_to_vec_zlib_with_limit(&compressed, expected)
        .map_err(|_| "Invalid or oversized PNG compressed data")?;
    if raw.len() != expected {
        return Err("Invalid PNG scanline length".into());
    }
    let row = row_size(w as usize);
    let scan = if interlace == 0 {
        unfilter(&raw, row, h as usize, channels)?
    } else {
        let mut scan = vec![0u8; row * h as usize];
        let mut offset = 0;
        for &(x, y, dx, dy) in passes {
            let pw = pass_size(w as usize, x, dx);
            let ph = pass_size(h as usize, y, dy);
            if pw == 0 || ph == 0 {
                continue;
            }
            let size = (row_size(pw) + 1) * ph;
            let pass = unfilter(&raw[offset..offset + size], row_size(pw), ph, channels)?;
            offset += size;
            for py in 0..ph {
                for px in 0..pw {
                    let dest_x = x + px * dx;
                    let dest_y = y + py * dy;
                    if depth < 8 {
                        let bit = px * usize::from(depth);
                        let shift = 8 - usize::from(depth) - bit % 8;
                        let sample =
                            (pass[py * row_size(pw) + bit / 8] >> shift) & ((1 << depth) - 1);
                        let dest_bit = dest_x * usize::from(depth);
                        scan[dest_y * row + dest_bit / 8] |=
                            sample << (8 - usize::from(depth) - dest_bit % 8);
                    } else {
                        let src = (py * pw + px) * channels;
                        let dst = dest_y * row + dest_x * channels;
                        scan[dst..dst + channels].copy_from_slice(&pass[src..src + channels]);
                    }
                }
            }
        }
        scan
    };
    Ok(PngScan {
        w,
        h,
        color,
        channels,
        depth,
        scan,
        palette,
        transparency,
    })
}

/// Convert grayscale PNG samples to binary PGM without reducing 16-bit precision.
pub fn heightmap_pgm(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let png = decode_scan_with_limits(
        bytes,
        gana_core::TiledHeightmap::MAX_SIDE as u32,
        crate::MAX_HEIGHTMAP_PNG_BYTES,
        true,
    )?;
    if png.color != 0 || !png.transparency.is_empty() {
        return Err("Heightmap PNG must be grayscale without transparency".into());
    }
    if png.w < 2 || png.h < 2 {
        return Err("Heightmap must be at least 2x2".into());
    }
    let max = (1u32 << png.depth) - 1;
    let mut out = format!("P5\n{} {}\n{max}\n", png.w, png.h).into_bytes();
    if png.depth >= 8 {
        out.extend_from_slice(&png.scan);
    } else {
        let row = png.scan.len() / png.h as usize;
        for pixels in png.scan.chunks_exact(row) {
            for x in 0..png.w as usize {
                let bit = x * usize::from(png.depth);
                let shift = 8 - usize::from(png.depth) - bit % 8;
                out.push((pixels[bit / 8] >> shift) & max as u8);
            }
        }
    }
    Ok(out)
}

/// Decode PNG images into bounded RGBA8 storage.
pub fn decode(bytes: &[u8]) -> Result<Texture, String> {
    scan_texture(decode_scan(bytes)?)
}

fn scan_texture(png: PngScan) -> Result<Texture, String> {
    let PngScan {
        w,
        h,
        color,
        channels,
        depth,
        scan,
        palette,
        transparency,
    } = png;
    let row = scan.len() / h as usize;
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    if depth < 8 {
        let mask = (1u8 << depth) - 1;
        let transparent_sample = if color == 0 && !transparency.is_empty() {
            Some(u16::from_be_bytes([transparency[0], transparency[1]]))
        } else {
            None
        };
        for row_bytes in scan.chunks_exact(row) {
            for x in 0..w as usize {
                let bit = x * usize::from(depth);
                let shift = 8 - usize::from(depth) - bit % 8;
                let sample = (row_bytes[bit / 8] >> shift) & mask;
                let rgba = if color == 3 {
                    let i = usize::from(sample);
                    let rgb = palette
                        .get(i * 3..i * 3 + 3)
                        .ok_or("PNG palette index out of range")?;
                    [
                        rgb[0],
                        rgb[1],
                        rgb[2],
                        transparency.get(i).copied().unwrap_or(255),
                    ]
                } else {
                    let gray = (u16::from(sample) * 255 / u16::from(mask)) as u8;
                    [
                        gray,
                        gray,
                        gray,
                        if transparent_sample == Some(u16::from(sample)) {
                            0
                        } else {
                            255
                        },
                    ]
                };
                pixels.extend_from_slice(&rgba);
            }
        }
        return Texture::new(w, h, pixels);
    }
    for raw_pixel in scan.chunks_exact(channels) {
        let mut samples = [0u8; 4];
        let bytes_per_sample = usize::from(depth / 8);
        for (sample, bytes) in samples
            .iter_mut()
            .zip(raw_pixel.chunks_exact(bytes_per_sample))
        {
            *sample = bytes[0];
        }
        let p = samples;
        let transparent = match color {
            0 if depth == 16 => transparency.as_slice() == &raw_pixel[..2],
            2 if depth == 16 => transparency.as_slice() == &raw_pixel[..6],
            0 => transparency == [0, p[0]],
            2 => transparency == [0, p[0], 0, p[1], 0, p[2]],
            _ => false,
        };
        let rgba = match color {
            0 => [p[0], p[0], p[0], if transparent { 0 } else { 255 }],
            2 => [p[0], p[1], p[2], if transparent { 0 } else { 255 }],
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

/// Decode a larger PNG into independently usable texture tiles. The PNG scan
/// remains resident during this offline operation, and RGBA storage is allocated
/// one tile at a time. Tile coordinates are pixel offsets in the source image.
pub(super) fn visit_tiles(
    bytes: &[u8],
    tile_side: u32,
    mut visit: impl FnMut(u32, u32, Texture) -> Result<(), String>,
) -> Result<(u32, u32), String> {
    if tile_side == 0 || tile_side > MAX_TEXTURE_SIDE || !tile_side.is_multiple_of(8) {
        return Err("Tile side must be a multiple of 8 between 8 and 1024".into());
    }
    let png = decode_scan(bytes)?;
    let row = png.scan.len() / png.h as usize;
    for y in (0..png.h).step_by(tile_side as usize) {
        for x in (0..png.w).step_by(tile_side as usize) {
            let w = tile_side.min(png.w - x);
            let h = tile_side.min(png.h - y);
            let (offset, tile_row) = if png.depth < 8 {
                (
                    x as usize * usize::from(png.depth) / 8,
                    (w as usize * usize::from(png.depth)).div_ceil(8),
                )
            } else {
                (x as usize * png.channels, w as usize * png.channels)
            };
            let mut scan = Vec::with_capacity(tile_row * h as usize);
            for sy in y..y + h {
                let start = sy as usize * row + offset;
                scan.extend_from_slice(&png.scan[start..start + tile_row]);
            }
            let tile = scan_texture(PngScan {
                w,
                h,
                color: png.color,
                channels: png.channels,
                depth: png.depth,
                scan,
                palette: png.palette.clone(),
                transparency: png.transparency.clone(),
            })?;
            visit(x, y, tile)?;
        }
    }
    Ok((png.w, png.h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    #[test]
    fn encoded_rgba_png_round_trips_and_checks_crc() {
        let texture = Texture::new(3, 2, (0..24).map(|i| (i * 11) as u8).collect()).unwrap();
        let bytes = encode(&texture);
        assert_eq!(decode(&bytes).unwrap(), texture);
        assert_eq!(crate::encode_png_texture(&texture), bytes);
        let mut corrupt = bytes;
        corrupt[20] ^= 1;
        assert!(decode(&corrupt).is_err());
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        out.extend(crc32(&out[start..]).to_be_bytes());
    }

    #[test]
    fn tiles_preserve_edges_and_packed_samples() {
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(
            &mut image,
            b"IHDR",
            &[0, 0, 0, 19, 0, 0, 0, 3, 2, 0, 0, 0, 0],
        );
        let scan = [0, 0x1b, 0x1b, 0x1b, 0x1b, 0x00].repeat(3);
        chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&scan, 6));
        chunk(&mut image, b"IEND", &[]);
        let full = decode(&image).unwrap();
        let mut positions = Vec::new();
        let dimensions = visit_tiles(&image, 8, |x, y, tile| {
            positions.push((x, y, tile.width(), tile.height()));
            for ty in 0..tile.height() {
                for tx in 0..tile.width() {
                    let a = ((ty * tile.width() + tx) * 4) as usize;
                    let b = (((y + ty) * full.width() + x + tx) * 4) as usize;
                    assert_eq!(&tile.pixels()[a..a + 4], &full.pixels()[b..b + 4]);
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(dimensions, (19, 3));
        assert_eq!(positions, [(0, 0, 8, 3), (8, 0, 8, 3), (16, 0, 3, 3)]);
        assert!(visit_tiles(&image, 7, |_, _, _| Ok(())).is_err());
        assert!(visit_tiles(&image, 8, |_, _, _| Err("stop".into())).is_err());
    }

    #[test]
    fn tiled_import_accepts_images_wider_than_single_texture_limit() {
        let width = 1031u32;
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(2u32.to_be_bytes());
        header.extend([8, 6, 0, 0, 0]);
        chunk(&mut image, b"IHDR", &header);
        let mut scan = Vec::new();
        for y in 0..2u8 {
            scan.push(0);
            for x in 0..width {
                scan.extend([x as u8, y, 42, 255]);
            }
        }
        chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&scan, 6));
        chunk(&mut image, b"IEND", &[]);
        assert_eq!(decode(&image).unwrap().width(), width);
        let mut tiles = Vec::new();
        assert_eq!(
            visit_tiles(&image, 1024, |x, y, tile| {
                tiles.push((x, y, tile.width(), tile.height(), tile.pixels()[0]));
                Ok(())
            })
            .unwrap(),
            (1031, 2)
        );
        assert_eq!(tiles, [(0, 0, 1024, 2, 0), (1024, 0, 7, 2, 0)]);
    }

    #[test]
    #[ignore = "large generated PNG decode benchmark"]
    fn tiled_png_scale_benchmark() {
        let (width, height) = (4096u32, 4096u32);
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        header.extend([8, 6, 0, 0, 0]);
        chunk(&mut image, b"IHDR", &header);
        let mut scan = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
        for y in 0..height {
            scan.push(0);
            for x in 0..width {
                scan.extend([(x / 16) as u8, (y / 16) as u8, 64, 255]);
            }
        }
        chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&scan, 1));
        chunk(&mut image, b"IEND", &[]);
        drop(scan);
        let start = std::time::Instant::now();
        let mut count = 0;
        assert_eq!(
            visit_tiles(&image, 1024, |x, y, tile| {
                assert_eq!((tile.width(), tile.height()), (1024, 1024));
                assert_eq!(
                    &tile.pixels()[..4],
                    &[(x / 16) as u8, (y / 16) as u8, 64, 255]
                );
                count += 1;
                Ok(())
            })
            .unwrap(),
            (width, height)
        );
        assert_eq!(count, 16);
        eprintln!(
            "4096x4096 PNG, {} compressed bytes, 16 tiles in {:?} (generation excluded)",
            image.len(),
            start.elapsed()
        );
    }

    #[test]
    fn grayscale_heightmaps_preserve_samples_and_reject_transparency() {
        let make = |depth: u8, scan: &[u8], transparency: bool| {
            let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
            chunk(
                &mut image,
                b"IHDR",
                &[0, 0, 0, 2, 0, 0, 0, 2, depth, 0, 0, 0, 0],
            );
            if transparency {
                chunk(&mut image, b"tRNS", &[0, 1]);
            }
            chunk(&mut image, b"IDAT", &compress_to_vec_zlib(scan, 6));
            chunk(&mut image, b"IEND", &[]);
            image
        };
        let image = make(16, &[0, 1, 0, 1, 1, 0, 0x80, 0, 0xff, 0xff], false);
        let pgm = heightmap_pgm(&image).unwrap();
        assert_eq!(&pgm[..13], b"P5\n2 2\n65535\n");
        assert_eq!(&pgm[13..], &[1, 0, 1, 1, 0x80, 0, 0xff, 0xff]);
        let field = gana_core::HeightField::decode_pgm(&pgm).unwrap();
        assert!(field.heights()[1] > field.heights()[0]);
        let packed = heightmap_pgm(&make(2, &[0, 0x10, 0, 0xe0], false)).unwrap();
        assert_eq!(&packed, b"P5\n2 2\n3\n\x00\x01\x03\x02");
        assert!(heightmap_pgm(&make(8, &[0, 1, 2, 0, 3, 4], true)).is_err());
        assert!(heightmap_pgm(&encode(&Texture::new(2, 2, vec![0; 16]).unwrap())).is_err());
    }

    #[test]
    fn large_heightmaps_and_textures_preserve_dimensions() {
        let side = 2049u32;
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = Vec::new();
        header.extend_from_slice(&side.to_be_bytes());
        header.extend_from_slice(&side.to_be_bytes());
        header.extend_from_slice(&[16, 0, 0, 0, 0]);
        chunk(&mut image, b"IHDR", &header);
        let mut raw = vec![0; (side as usize * 2 + 1) * side as usize];
        let end = raw.len();
        raw[end - 2..].copy_from_slice(&[0xab, 0xcd]);
        chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&raw, 0));
        chunk(&mut image, b"IEND", &[]);
        assert!(image.len() > 8 * 1024 * 1024);
        let texture = decode(&image).unwrap();
        assert_eq!((texture.width(), texture.height()), (side, side));
        assert_eq!(
            &texture.pixels()[texture.pixels().len() - 4..],
            &[0xab, 0xab, 0xab, 255]
        );
        let pgm = heightmap_pgm(&image).unwrap();
        assert_eq!(&pgm[pgm.len() - 2..], &[0xab, 0xcd]);
        let map = gana_core::TiledHeightmap::decode(&pgm).unwrap();
        assert_eq!((map.dimensions().0, map.dimensions().1), (2049, 2049));

        let mut oversized = b"\x89PNG\r\n\x1a\n".to_vec();
        header[..4]
            .copy_from_slice(&((gana_core::TiledHeightmap::MAX_SIDE + 1) as u32).to_be_bytes());
        chunk(&mut oversized, b"IHDR", &header);
        chunk(&mut oversized, b"IEND", &[]);
        assert!(heightmap_pgm(&oversized)
            .unwrap_err()
            .contains("dimensions"));
    }
    #[test]
    fn rejects_invalid_png_chunk_order_and_accepts_split_image_data() {
        let make = |chunks: &[(&[u8; 4], &[u8])]| {
            let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
            chunk(
                &mut image,
                b"IHDR",
                &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0],
            );
            for &(kind, data) in chunks {
                chunk(&mut image, kind, data);
            }
            chunk(&mut image, b"IEND", &[]);
            decode(&image)
        };
        let data = compress_to_vec_zlib(&[0, 10, 20, 30], 6);
        let (a, b) = data.split_at(data.len() / 2);
        assert_eq!(
            make(&[(b"IDAT", a), (b"IDAT", b)]).unwrap().pixels(),
            &[10, 20, 30, 255]
        );
        assert!(make(&[(b"IDAT", a), (b"tEXt", b"note"), (b"IDAT", b)]).is_err());
        assert!(make(&[(b"IDAT", &data), (b"PLTE", &[1, 2, 3])]).is_err());
        assert!(make(&[(b"tRNS", &[]), (b"IDAT", &data)]).is_err());
        assert!(make(&[
            (b"tRNS", &[0, 10, 0, 20, 0, 30]),
            (b"PLTE", &[1, 2, 3]),
            (b"IDAT", &data)
        ])
        .is_err());
        assert!(make(&[(b"abct", &[]), (b"IDAT", &data)]).is_err());
    }

    #[test]
    fn adam7_passes_reconstruct_color_and_packed_pixels() {
        let png = |w: u32, h: u32, depth: u8, color: u8, interlace: u8, raw: &[u8]| {
            let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut header = Vec::new();
            header.extend(w.to_be_bytes());
            header.extend(h.to_be_bytes());
            header.extend([depth, color, 0, 0, interlace]);
            chunk(&mut image, b"IHDR", &header);
            chunk(&mut image, b"IDAT", &compress_to_vec_zlib(raw, 6));
            chunk(&mut image, b"IEND", &[]);
            decode(&image)
        };
        let passes = [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ];
        for (w, h) in [(1usize, 1usize), (2, 3), (9, 11)] {
            let pixel = |x: usize, y: usize| [(x * 17) as u8, (y * 19) as u8, (x + y) as u8, 200];
            let mut raw = Vec::new();
            let mut expected = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    expected.extend(pixel(x, y));
                }
            }
            for (sx, sy, dx, dy) in passes {
                for y in (sy..h).step_by(dy) {
                    if sx >= w {
                        continue;
                    }
                    raw.push(1); // Sub filter, with a four-byte pixel stride.
                    let mut previous = [0u8; 4];
                    for x in (sx..w).step_by(dx) {
                        let p = pixel(x, y);
                        for i in 0..4 {
                            raw.push(p[i].wrapping_sub(previous[i]));
                        }
                        previous = p;
                    }
                }
            }
            let image = png(w as u32, h as u32, 8, 6, 1, &raw).unwrap();
            assert_eq!(image.pixels(), expected);
            assert!(png(w as u32, h as u32, 8, 6, 1, &raw[..raw.len() - 1]).is_err());

            let mut packed = Vec::new();
            for (sx, sy, dx, dy) in passes {
                for y in (sy..h).step_by(dy) {
                    if sx >= w {
                        continue;
                    }
                    packed.push(0);
                    let mut byte = 0;
                    let mut bits = 0;
                    for x in (sx..w).step_by(dx) {
                        byte |= (((x + y) % 4) as u8) << (6 - bits);
                        bits += 2;
                        if bits == 8 {
                            packed.push(byte);
                            byte = 0;
                            bits = 0;
                        }
                    }
                    if bits != 0 {
                        packed.push(byte);
                    }
                }
            }
            let image = png(w as u32, h as u32, 2, 0, 1, &packed).unwrap();
            for y in 0..h {
                for x in 0..w {
                    let gray = ((x + y) % 4) as u8 * 85;
                    assert_eq!(
                        &image.pixels()[(y * w + x) * 4..(y * w + x + 1) * 4],
                        &[gray, gray, gray, 255]
                    );
                }
            }
        }
    }

    #[test]
    fn decodes_packed_grayscale_and_palette_rows() {
        let image =
            |depth: u8, color: u8, width: u32, rows: &[u8], palette: &[u8], alpha: &[u8]| {
                let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
                let mut header = Vec::new();
                header.extend(width.to_be_bytes());
                header.extend(2u32.to_be_bytes());
                header.extend([depth, color, 0, 0, 0]);
                chunk(&mut image, b"IHDR", &header);
                if !palette.is_empty() {
                    chunk(&mut image, b"PLTE", palette);
                }
                if !alpha.is_empty() {
                    chunk(&mut image, b"tRNS", alpha);
                }
                chunk(&mut image, b"IDAT", &compress_to_vec_zlib(rows, 6));
                chunk(&mut image, b"IEND", &[]);
                decode(&image)
            };
        // Each row has its own padding. The second row uses the Up filter.
        let gray = image(1, 0, 9, &[0, 0xaa, 0x80, 2, 0xab, 0x80], &[], &[0, 1]).unwrap();
        assert_eq!(&gray.pixels()[..8], &[255, 255, 255, 0, 0, 0, 0, 255]);
        assert_eq!(&gray.pixels()[36..44], &[0, 0, 0, 255, 255, 255, 255, 0]);
        let palette = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
        let indexed = image(
            2,
            3,
            5,
            &[0, 0x1b, 0x40, 0, 0xe4, 0x80],
            &palette,
            &[0, 128],
        )
        .unwrap();
        assert_eq!(
            &indexed.pixels()[..16],
            &[10, 20, 30, 0, 40, 50, 60, 128, 70, 80, 90, 255, 100, 110, 120, 255]
        );
        let gray4 = image(4, 0, 3, &[0, 0x0f, 0x80, 0, 0x12, 0x30], &[], &[]).unwrap();
        assert_eq!(
            &gray4.pixels()[..12],
            &[0, 0, 0, 255, 255, 255, 255, 255, 136, 136, 136, 255]
        );
        assert!(image(1, 3, 1, &[0, 0, 0, 0], &palette, &[]).is_err());
        assert!(image(2, 3, 1, &[0, 0xc0, 0, 0], &palette[..3], &[]).is_err());
    }

    #[test]
    fn decodes_sixteen_bit_samples_and_transparency_after_unfiltering() {
        let image = |color: u8, width: u32, row: Vec<u8>, transparent: &[u8]| {
            let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut header = Vec::new();
            header.extend(width.to_be_bytes());
            header.extend(1u32.to_be_bytes());
            header.extend([16, color, 0, 0, 0]);
            chunk(&mut image, b"IHDR", &header);
            if !transparent.is_empty() {
                chunk(&mut image, b"tRNS", transparent);
            }
            chunk(&mut image, b"IDAT", &compress_to_vec_zlib(&row, 6));
            chunk(&mut image, b"IEND", &[]);
            decode(&image).unwrap()
        };
        // Sub filter uses the full byte stride of a 16-bit RGBA pixel.
        let rgba = image(
            6,
            2,
            vec![
                1, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x10, 0x01, 0x10, 0x01, 0x10,
                0x01, 0x10, 0x01,
            ],
            &[],
        );
        assert_eq!(
            rgba.pixels(),
            &[0x12, 0x56, 0x9a, 0xde, 0x22, 0x66, 0xaa, 0xee]
        );
        let gray = image(0, 2, vec![0, 0x12, 0x34, 0x12, 0x35], &[0x12, 0x34]);
        assert_eq!(gray.pixels(), &[0x12, 0x12, 0x12, 0, 0x12, 0x12, 0x12, 255]);
        let rgb = image(2, 1, vec![0, 1, 2, 3, 4, 5, 6], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(rgb.pixels(), &[1, 3, 5, 0]);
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
