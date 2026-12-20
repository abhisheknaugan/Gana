use crate::{read_file, u32_at};
use gana_core::AudioClip;
use std::path::Path;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let v = bytes.get(offset..offset + 2).ok_or("Truncated WAV")?;
    Ok(u16::from_le_bytes([v[0], v[1]]))
}

/// Decode mono or stereo RIFF WAVE PCM and IEEE float samples.
pub fn decode_wav(bytes: &[u8]) -> Result<AudioClip, String> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Invalid RIFF WAVE header".into());
    }
    let end = (u32_at(bytes, 4)? as usize)
        .checked_add(8)
        .ok_or("WAV size overflow")?;
    if end > bytes.len() || end < 12 {
        return Err("Truncated WAV container".into());
    }
    let mut format = None;
    let mut data = None;
    let mut cursor = 12;
    while cursor < end {
        let header = bytes.get(cursor..cursor + 8).ok_or("Truncated WAV chunk")?;
        let size = u32_at(header, 4)? as usize;
        let start = cursor + 8;
        let stop = start.checked_add(size).ok_or("WAV chunk overflow")?;
        if stop > end {
            return Err("WAV chunk exceeds container".into());
        }
        match &header[..4] {
            b"fmt " => {
                if format.is_some() || size < 16 {
                    return Err("Invalid WAV format chunk".into());
                }
                format = Some(&bytes[start..stop]);
            }
            b"data" => {
                if data.is_some() {
                    return Err("Multiple WAV data chunks".into());
                }
                data = Some(&bytes[start..stop]);
            }
            _ => {}
        }
        cursor = stop.checked_add(size & 1).ok_or("WAV padding overflow")?;
        if cursor > end {
            return Err("Missing WAV padding".into());
        }
    }
    let fmt = format.ok_or("Missing WAV format")?;
    let data = data.ok_or("Missing WAV data")?;
    let encoding = u16_at(fmt, 0)?;
    let channels = u16_at(fmt, 2)?;
    let rate = u32_at(fmt, 4)?;
    let byte_rate = u32_at(fmt, 8)?;
    let align = u16_at(fmt, 12)?;
    let bits = u16_at(fmt, 14)?;
    if !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
        || !(1..=2).contains(&channels)
        || !(8_000..=192_000).contains(&rate)
    {
        return Err("Unsupported WAV encoding".into());
    }
    let size = usize::from(bits / 8);
    if usize::from(align) != size * usize::from(channels)
        || byte_rate != rate * u32::from(align)
        || data.len() % usize::from(align) != 0
        || data.len() / size > 64 * 1024 * 1024
    {
        return Err("Invalid WAV block layout".into());
    }
    let mut samples = Vec::with_capacity(data.len() / size);
    for sample in data.chunks_exact(size) {
        let value = match (encoding, bits) {
            (1, 8) => (f32::from(sample[0]) - 128.) / 128.,
            (1, 16) => f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.,
            (1, 24) => {
                let n = i32::from_le_bytes([0, sample[0], sample[1], sample[2]]);
                n as f32 / 2147483648.
            }
            (1, 32) => i32::from_le_bytes(sample.try_into().unwrap()) as f32 / 2147483648.,
            (3, 32) => f32::from_le_bytes(sample.try_into().unwrap()),
            _ => unreachable!(),
        };
        samples.push(value);
    }
    AudioClip::new(rate, channels, samples)
}

pub fn import_wav(path: &Path) -> Result<AudioClip, String> {
    decode_wav(&read_file(path, 128 * 1024 * 1024)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_pcm_and_skips_padded_chunks() {
        let mut wav = b"RIFF".to_vec();
        wav.extend(42_u32.to_le_bytes());
        wav.extend(b"WAVEJUNK");
        wav.extend(1_u32.to_le_bytes());
        wav.extend([9, 0]);
        wav.extend(b"fmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend(1_u16.to_le_bytes());
        wav.extend(1_u16.to_le_bytes());
        wav.extend(8000_u32.to_le_bytes());
        wav.extend(16000_u32.to_le_bytes());
        wav.extend(2_u16.to_le_bytes());
        wav.extend(16_u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(2_u32.to_le_bytes());
        wav.extend(i16::MIN.to_le_bytes());
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        let clip = decode_wav(&wav).unwrap();
        assert_eq!(clip.samples(), [-1.]);
        assert!(decode_wav(&wav[..wav.len() - 1]).is_err());
    }
}
