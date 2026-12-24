use gana_core::{Texture, MAX_TEXTURE_SIDE};

const MAX_FILE: usize = 8 * 1024 * 1024;

fn word(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let data = bytes.get(offset..offset + 2).ok_or("Truncated BMP")?;
    Ok(u16::from_le_bytes([data[0], data[1]]))
}

fn dword(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let data = bytes.get(offset..offset + 4).ok_or("Truncated BMP")?;
    Ok(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

fn channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 255;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let sample = (value & mask) >> shift;
    ((u64::from(sample) * 255 + u64::from(max) / 2) / u64::from(max)) as u8
}

fn valid_masks(masks: [u32; 4], depth: u16) -> bool {
    let mut used = 0;
    for (index, mask) in masks.into_iter().enumerate() {
        if mask == 0 {
            if index < 3 {
                return false;
            }
            continue;
        }
        let shifted = mask >> mask.trailing_zeros();
        if shifted & shifted.wrapping_add(1) != 0
            || mask & used != 0
            || (depth < 32 && mask >> depth != 0)
        {
            return false;
        }
        used |= mask;
    }
    true
}

/// Decode bounded Windows BMP images into top-left RGBA8.
pub(super) fn decode(bytes: &[u8]) -> Result<Texture, String> {
    if bytes.len() > MAX_FILE || bytes.get(..2) != Some(b"BM") {
        return Err("Expected a BMP image within the 8 MB limit".into());
    }
    let file_size = dword(bytes, 2)? as usize;
    let start = dword(bytes, 10)? as usize;
    let dib = dword(bytes, 14)? as usize;
    if !matches!(dib, 40 | 52 | 56 | 108 | 124)
        || 14 + dib > bytes.len()
        || (file_size != 0 && (file_size > bytes.len() || start > file_size))
    {
        return Err("Unsupported or truncated BMP header".into());
    }
    let width = dword(bytes, 18)? as i32;
    let signed_height = dword(bytes, 22)? as i32;
    let height = signed_height.checked_abs().ok_or("Invalid BMP height")?;
    let depth = word(bytes, 28)?;
    let compression = dword(bytes, 30)?;
    if width <= 0
        || height <= 0
        || width as u32 > MAX_TEXTURE_SIDE
        || height as u32 > MAX_TEXTURE_SIDE
        || word(bytes, 26)? != 1
        || !matches!(depth, 8 | 16 | 24 | 32)
        || !(compression == 0 || (compression == 3 && matches!(depth, 16 | 32)))
    {
        return Err("Unsupported BMP dimensions, depth or compression".into());
    }
    let mut metadata_end = 14 + dib;
    let masks = if compression == 3 {
        let offset = if dib == 40 {
            metadata_end += 12;
            54
        } else {
            54
        };
        [
            dword(bytes, offset)?,
            dword(bytes, offset + 4)?,
            dword(bytes, offset + 8)?,
            if dib >= 56 {
                dword(bytes, offset + 12)?
            } else {
                0
            },
        ]
    } else if depth == 16 {
        [0x7c00, 0x03e0, 0x001f, 0]
    } else {
        [0x00ff0000, 0x0000ff00, 0x000000ff, 0]
    };
    if matches!(depth, 16 | 32) && !valid_masks(masks, depth) {
        return Err("Invalid BMP channel masks".into());
    }
    let mut palette = Vec::new();
    if depth == 8 {
        let used = dword(bytes, 46)? as usize;
        let count = if used == 0 { 256 } else { used };
        if count > 256 {
            return Err("Invalid BMP palette size".into());
        }
        let end = metadata_end
            .checked_add(count * 4)
            .ok_or("BMP palette overflow")?;
        let entries = bytes
            .get(metadata_end..end)
            .ok_or("Truncated BMP palette")?;
        for entry in entries.as_chunks::<4>().0 {
            palette.push([entry[2], entry[1], entry[0], 255]);
        }
        metadata_end = end;
    }
    let (width, height) = (width as usize, height as usize);
    let stride = (width * usize::from(depth)).div_ceil(32) * 4;
    let end = start
        .checked_add(stride * height)
        .ok_or("BMP pixel size overflow")?;
    if start < metadata_end || end > bytes.len() || (file_size != 0 && end > file_size) {
        return Err("Truncated or overlapping BMP pixel data".into());
    }
    let mut pixels = vec![0; width * height * 4];
    for y in 0..height {
        let row = if signed_height < 0 { y } else { height - 1 - y };
        let data = &bytes[start + row * stride..start + (row + 1) * stride];
        for x in 0..width {
            let rgba = match depth {
                8 => *palette
                    .get(usize::from(data[x]))
                    .ok_or("BMP palette index out of range")?,
                24 => [data[x * 3 + 2], data[x * 3 + 1], data[x * 3], 255],
                _ => {
                    let value = if depth == 16 {
                        u32::from(word(data, x * 2)?)
                    } else {
                        dword(data, x * 4)?
                    };
                    masks.map(|mask| channel(value, mask))
                }
            };
            let dst = (y * width + x) * 4;
            pixels[dst..dst + 4].copy_from_slice(&rgba);
        }
    }
    Texture::new(width as u32, height as u32, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(
        width: i32,
        height: i32,
        depth: u16,
        compression: u32,
        extra: &[u8],
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = vec![0; 54];
        out[..2].copy_from_slice(b"BM");
        out[2..6].copy_from_slice(&((54 + extra.len() + data.len()) as u32).to_le_bytes());
        out[10..14].copy_from_slice(&((54 + extra.len()) as u32).to_le_bytes());
        out[14..18].copy_from_slice(&40u32.to_le_bytes());
        out[18..22].copy_from_slice(&width.to_le_bytes());
        out[22..26].copy_from_slice(&height.to_le_bytes());
        out[26..28].copy_from_slice(&1u16.to_le_bytes());
        out[28..30].copy_from_slice(&depth.to_le_bytes());
        out[30..34].copy_from_slice(&compression.to_le_bytes());
        out.extend_from_slice(extra);
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn decodes_padded_bottom_up_and_top_down_rows() {
        let data = [255, 0, 0, 0, 0, 0, 255, 0];
        assert_eq!(
            decode(&image(1, 2, 24, 0, &[], &data)).unwrap().pixels(),
            &[255, 0, 0, 255, 0, 0, 255, 255]
        );
        assert_eq!(
            decode(&image(1, -2, 24, 0, &[], &data)).unwrap().pixels(),
            &[0, 0, 255, 255, 255, 0, 0, 255]
        );
    }

    #[test]
    fn fitted_terrain_import_is_explicit_and_preserves_source() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-terrain-image-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("layer.bmp");
        let pixels = [0u8, 0, 255].repeat(300 * 150);
        let bytes = image(300, 150, 24, 0, &[], &pixels);
        std::fs::write(&path, &bytes).unwrap();
        let error = crate::import_terrain_texture(&path).unwrap_err();
        assert!(error.contains("300x150"));
        assert!(error.contains("256"));
        assert!(error.contains("gana_terrain_fit"));
        let fitted =
            crate::import_terrain_texture_fitted(&path, gana_core::TextureUsage::Color).unwrap();
        assert_eq!((fitted.width(), fitted.height()), (256, 128));
        assert_eq!(&fitted.pixels()[..4], &[255, 0, 0, 255]);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn decodes_palette_and_bitfield_channels() {
        let mut indexed = image(2, 1, 8, 0, &[0, 0, 255, 0, 0, 255, 0, 0], &[0, 1, 0, 0]);
        indexed[46..50].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(
            decode(&indexed).unwrap().pixels(),
            &[255, 0, 0, 255, 0, 255, 0, 255]
        );
        let masks: Vec<_> = [0xf800u32, 0x07e0, 0x001f]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let bytes = image(1, 1, 16, 3, &masks, &[0xe0, 0x07, 0, 0]);
        assert_eq!(decode(&bytes).unwrap().pixels(), &[0, 255, 0, 255]);
    }

    #[test]
    fn rejects_invalid_masks_offsets_and_dimensions() {
        assert!(decode(&[]).is_err());
        assert!(decode(&image(1025, 1, 24, 0, &[], &[])).is_err());
        assert!(decode(&image(1, i32::MIN, 24, 0, &[], &[])).is_err());
        assert!(decode(&image(1, 1, 24, 1, &[], &[0; 4])).is_err());
        let masks: Vec<_> = [0x7c00u32, 0x7c00, 0x001f]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        assert!(decode(&image(1, 1, 16, 3, &masks, &[0; 4])).is_err());
        let mut bytes = image(1, 1, 24, 0, &[], &[0; 4]);
        bytes[10..14].copy_from_slice(&20u32.to_le_bytes());
        assert!(decode(&bytes).is_err());
    }
}
