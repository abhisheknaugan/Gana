use gana_core::Texture;
use jpeg_decoder::{Decoder, PixelFormat};
use std::io::Cursor;

/// Decode supported grayscale and RGB JPEGs with bounded output dimensions.
pub(super) fn decode(bytes: &[u8]) -> Result<Texture, String> {
    if !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err("Expected a JPEG image".into());
    }
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder
        .read_info()
        .map_err(|e| format!("Invalid JPEG: {e}"))?;
    let info = decoder.info().ok_or("Missing JPEG metadata")?;
    if info.width == 0
        || info.height == 0
        || !matches!(info.pixel_format, PixelFormat::L8 | PixelFormat::RGB24)
    {
        return Err("Unsupported JPEG dimensions or color format".into());
    }
    let count = usize::from(info.width) * usize::from(info.height);
    let bytes = count.checked_mul(4).ok_or("JPEG dimensions overflow")?;
    decoder.set_max_decoding_buffer_size(bytes);
    let data = decoder.decode().map_err(|e| format!("Invalid JPEG: {e}"))?;
    if data.len() != count * info.pixel_format.pixel_bytes() {
        return Err("Invalid JPEG pixel data length".into());
    }
    let mut pixels = Vec::with_capacity(count * 4);
    match info.pixel_format {
        PixelFormat::L8 => {
            for value in data {
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        PixelFormat::RGB24 => {
            for rgb in data.as_chunks::<3>().0 {
                pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        _ => return Err("Unsupported JPEG color format".into()),
    }
    Texture::new(u32::from(info.width), u32::from(info.height), pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_rgb_and_rejects_invalid_dimensions() {
        let source = include_bytes!("../../../examples/assets/texture-test.jpg");
        let image = decode(source).unwrap();
        assert_eq!((image.width(), image.height()), (2, 2));
        for pixel in image.pixels().as_chunks::<4>().0 {
            assert!((i16::from(pixel[0]) - 40).abs() < 5);
            assert!((i16::from(pixel[1]) - 120).abs() < 5);
            assert!((i16::from(pixel[2]) - 200).abs() < 5);
            assert_eq!(pixel[3], 255);
        }
        assert!(decode(&source[..20]).is_err());
        let mut oversized = source.to_vec();
        let frame = oversized
            .windows(2)
            .position(|w| w == [0xff, 0xc0])
            .unwrap();
        oversized[frame + 7..frame + 9].copy_from_slice(&0u16.to_be_bytes());
        assert!(decode(&oversized).is_err());
    }
}
