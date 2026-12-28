use gana_core::Texture;

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], String> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or("TGA offset overflow")?;
        let data = self
            .bytes
            .get(self.offset..end)
            .ok_or("Truncated TGA image")?;
        self.offset = end;
        Ok(data)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
}

fn color(bytes: &[u8], alpha_bits: u8) -> Result<[u8; 4], String> {
    match bytes.len() {
        2 => {
            let word = u16::from_le_bytes([bytes[0], bytes[1]]);
            let expand = |v: u16| ((v << 3) | (v >> 2)) as u8;
            Ok([
                expand((word >> 10) & 31),
                expand((word >> 5) & 31),
                expand(word & 31),
                if alpha_bits == 1 && word & 0x8000 == 0 {
                    0
                } else {
                    255
                },
            ])
        }
        3 => Ok([bytes[2], bytes[1], bytes[0], 255]),
        4 => Ok([
            bytes[2],
            bytes[1],
            bytes[0],
            if alpha_bits == 8 { bytes[3] } else { 255 },
        ]),
        _ => Err("Unsupported TGA color depth".into()),
    }
}

/// Decode a bounded, non-interleaved TGA into top-left RGBA8.
pub(super) fn decode(bytes: &[u8]) -> Result<Texture, String> {
    let mut reader = Reader { bytes, offset: 0 };
    let header = reader.take(18)?;
    let (id_len, map_type, kind) = (header[0], header[1], header[2]);
    let map_start = u16::from_le_bytes([header[3], header[4]]) as usize;
    let map_len = u16::from_le_bytes([header[5], header[6]]) as usize;
    let map_depth = header[7];
    let width = u16::from_le_bytes([header[12], header[13]]) as u32;
    let height = u16::from_le_bytes([header[14], header[15]]) as u32;
    let depth = header[16];
    let descriptor = header[17];
    let alpha_bits = descriptor & 15;
    if width == 0 || height == 0 {
        return Err("TGA dimensions exceed the texture limit".into());
    }
    if descriptor & 0xc0 != 0 {
        return Err("Interleaved TGA images are unsupported".into());
    }
    let (format, rle) = match kind {
        1 => (1, false),
        2 => (2, false),
        3 => (3, false),
        9 => (1, true),
        10 => (2, true),
        11 => (3, true),
        _ => return Err("Unsupported TGA image type".into()),
    };
    let valid_depth = match format {
        1 => {
            matches!(depth, 8 | 16)
                && map_type == 1
                && map_len > 0
                && matches!(map_depth, 15 | 16 | 24 | 32)
        }
        2 => matches!(depth, 15 | 16 | 24 | 32) && map_type == 0 && map_len == 0,
        _ => matches!(depth, 8 | 16) && map_type == 0 && map_len == 0,
    };
    if !valid_depth || map_start.checked_add(map_len).is_none_or(|n| n > 65536) {
        return Err("Unsupported TGA pixel or color map format".into());
    }
    reader.take(usize::from(id_len))?;
    let mut palette = Vec::with_capacity(map_len);
    if format == 1 {
        let size = usize::from(map_depth).div_ceil(8);
        for _ in 0..map_len {
            let palette_alpha = if map_depth == 32 { 8 } else { alpha_bits };
            palette.push(color(reader.take(size)?, palette_alpha)?);
        }
    }
    let pixel_size = usize::from(depth).div_ceil(8);
    let read_pixel = |reader: &mut Reader<'_>| -> Result<[u8; 4], String> {
        let raw = reader.take(pixel_size)?;
        match format {
            1 => {
                let index = if depth == 8 {
                    usize::from(raw[0])
                } else {
                    usize::from(u16::from_le_bytes([raw[0], raw[1]]))
                };
                palette
                    .get(
                        index
                            .checked_sub(map_start)
                            .ok_or("TGA palette index out of range")?,
                    )
                    .copied()
                    .ok_or_else(|| "TGA palette index out of range".into())
            }
            2 => color(raw, alpha_bits),
            _ => Ok([
                raw[0],
                raw[0],
                raw[0],
                if depth == 16 { raw[1] } else { 255 },
            ]),
        }
    };
    let count = (width as usize)
        .checked_mul(height as usize)
        .ok_or("TGA dimensions overflow")?;
    let size = count.checked_mul(4).ok_or("TGA dimensions overflow")?;
    let minimum = if rle {
        count.div_ceil(128).checked_mul(1 + pixel_size)
    } else {
        count.checked_mul(pixel_size)
    }
    .ok_or("TGA size overflow")?;
    if bytes.len() - reader.offset < minimum {
        return Err("Truncated TGA image".into());
    }
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(size)
        .map_err(|_| "Insufficient memory for TGA")?;
    pixels.resize(size, 0);
    let mut written = 0;
    let mut put = |index: usize, rgba: [u8; 4]| {
        let x = index % width as usize;
        let y = index / width as usize;
        let x = if descriptor & 0x10 != 0 {
            width as usize - 1 - x
        } else {
            x
        };
        let y = if descriptor & 0x20 == 0 {
            height as usize - 1 - y
        } else {
            y
        };
        let dst = (y * width as usize + x) * 4;
        pixels[dst..dst + 4].copy_from_slice(&rgba);
    };
    while written < count {
        let packet = if rle { reader.byte()? } else { 0 };
        let run = if rle {
            usize::from(packet & 0x7f) + 1
        } else {
            1
        };
        if run > count - written {
            return Err("TGA packet exceeds image dimensions".into());
        }
        if rle && packet & 0x80 != 0 {
            let rgba = read_pixel(&mut reader)?;
            for index in written..written + run {
                put(index, rgba);
            }
        } else {
            for index in written..written + run {
                put(index, read_pixel(&mut reader)?);
            }
        }
        written += run;
    }
    Texture::new(width, height, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(kind: u8, width: u16, height: u16, depth: u8, descriptor: u8, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 18];
        bytes[2] = kind;
        bytes[12..14].copy_from_slice(&width.to_le_bytes());
        bytes[14..16].copy_from_slice(&height.to_le_bytes());
        bytes[16] = depth;
        bytes[17] = descriptor;
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn converts_tga_origins_and_bgr_channels() {
        let bytes = image(2, 2, 2, 24, 0x10, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(
            decode(&bytes).unwrap().pixels(),
            &[12, 11, 10, 255, 9, 8, 7, 255, 6, 5, 4, 255, 3, 2, 1, 255]
        );
        let bytes = image(2, 1, 1, 16, 0x21, &[0x00, 0x7c]);
        assert_eq!(decode(&bytes).unwrap().pixels(), &[255, 0, 0, 0]);
        let bytes = image(2, 1, 1, 32, 0x20, &[3, 2, 1, 0]);
        assert_eq!(decode(&bytes).unwrap().pixels(), &[1, 2, 3, 255]);
        let bytes = image(2, 1, 1, 32, 0x28, &[3, 2, 1, 42]);
        assert_eq!(decode(&bytes).unwrap().pixels(), &[1, 2, 3, 42]);
    }

    #[test]
    fn decodes_rle_grayscale_and_palette_indices() {
        let bytes = image(11, 4, 1, 16, 0x28, &[0x81, 30, 40, 1, 50, 60, 70, 80]);
        assert_eq!(
            decode(&bytes).unwrap().pixels(),
            &[30, 30, 30, 40, 30, 30, 30, 40, 50, 50, 50, 60, 70, 70, 70, 80]
        );
        let mut bytes = image(1, 2, 1, 8, 0x20, &[0, 0, 255, 0, 255, 0, 3, 4]);
        bytes[1] = 1;
        bytes[3..5].copy_from_slice(&3u16.to_le_bytes());
        bytes[5..7].copy_from_slice(&2u16.to_le_bytes());
        bytes[7] = 24;
        assert_eq!(
            decode(&bytes).unwrap().pixels(),
            &[255, 0, 0, 255, 0, 255, 0, 255]
        );
        *bytes.last_mut().unwrap() = 5;
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn rejects_truncated_oversized_and_invalid_packets() {
        assert!(decode(&[]).is_err());
        assert!(decode(&image(2, 1025, 1, 24, 0, &[])).is_err());
        assert!(decode(&image(2, 1, 1, 24, 0xc0, &[0; 3])).is_err());
        assert!(decode(&image(10, 1, 1, 24, 0, &[0x81, 0, 0, 0])).is_err());
        assert!(decode(&image(10, 2, 1, 24, 0, &[1, 0, 0, 0])).is_err());
    }
}
