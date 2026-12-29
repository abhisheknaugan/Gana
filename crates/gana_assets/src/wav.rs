use crate::{read_file, u32_at};
use gana_core::{AudioClip, PcmSource};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let v = bytes.get(offset..offset + 2).ok_or("Truncated WAV")?;
    Ok(u16::from_le_bytes([v[0], v[1]]))
}

fn decode_sample(encoding: u16, bits: u16, sample: &[u8]) -> Result<f32, String> {
    let value = match (encoding, bits) {
        (1, 8) => (f32::from(sample[0]) - 128.) / 128.,
        (1, 16) => f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.,
        (1, 24) => i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) as f32 / 2147483648.,
        (1, 32) => i32::from_le_bytes(sample.try_into().unwrap()) as f32 / 2147483648.,
        (3, 32) => f32::from_le_bytes(sample.try_into().unwrap()),
        _ => return Err("Unsupported WAV encoding".into()),
    };
    if !value.is_finite() || !(-1. ..=1.).contains(&value) {
        return Err("Invalid WAV sample".into());
    }
    Ok(value)
}

/// Seekable RIFF PCM or float WAV reader. Opening scans chunk headers only.
pub struct WavStream<R> {
    reader: R,
    encoding: u16,
    bits: u16,
    channels: usize,
    rate: u32,
    data_offset: u64,
    frames: u64,
}

impl<R: Read + Seek> WavStream<R> {
    pub fn new(mut reader: R) -> Result<Self, String> {
        let mut header = [0; 12];
        reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        reader.read_exact(&mut header).map_err(|e| e.to_string())?;
        if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
            return Err("Invalid RIFF WAVE header".into());
        }
        let end = u64::from(u32_at(&header, 4)?) + 8;
        let length = reader.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        if end < 12 || end > length {
            return Err("Truncated WAV container".into());
        }
        let mut cursor = 12u64;
        let mut format = None;
        let mut data = None;
        while cursor < end {
            if end - cursor < 8 {
                return Err("Truncated WAV chunk".into());
            }
            reader
                .seek(SeekFrom::Start(cursor))
                .map_err(|e| e.to_string())?;
            let mut chunk = [0; 8];
            reader.read_exact(&mut chunk).map_err(|e| e.to_string())?;
            let size = u64::from(u32_at(&chunk, 4)?);
            let start = cursor + 8;
            let stop = start + size;
            cursor = stop + (size & 1);
            if cursor > end {
                return Err("WAV chunk exceeds container".into());
            }
            match &chunk[..4] {
                b"fmt " => {
                    if format.is_some() || size < 16 {
                        return Err("Invalid WAV format chunk".into());
                    }
                    let mut fmt = [0; 16];
                    reader.read_exact(&mut fmt).map_err(|e| e.to_string())?;
                    format = Some(fmt);
                }
                b"data" if data.is_some() => return Err("Multiple WAV data chunks".into()),
                b"data" => data = Some((start, size)),
                _ => {}
            }
        }
        let fmt = format.ok_or("Missing WAV format")?;
        let (data_offset, size) = data.ok_or("Missing WAV data")?;
        let encoding = u16_at(&fmt, 0)?;
        let channels = usize::from(u16_at(&fmt, 2)?);
        let rate = u32_at(&fmt, 4)?;
        let byte_rate = u32_at(&fmt, 8)?;
        let align = u16_at(&fmt, 12)?;
        let bits = u16_at(&fmt, 14)?;
        if !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
            || !(1..=2).contains(&channels)
            || !(8_000..=192_000).contains(&rate)
        {
            return Err("Unsupported WAV encoding".into());
        }
        if usize::from(align) != usize::from(bits / 8) * channels
            || byte_rate != rate * u32::from(align)
            || size % u64::from(align) != 0
            || size == 0
        {
            return Err("Invalid WAV block layout".into());
        }
        Ok(Self {
            reader,
            encoding,
            bits,
            channels,
            rate,
            data_offset,
            frames: size / u64::from(align),
        })
    }
}

impl WavStream<std::fs::File> {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::new(std::fs::File::open(path).map_err(|e| e.to_string())?)
    }
}

impl<R: Read + Seek + Send + 'static> PcmSource for WavStream<R> {
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn channels(&self) -> usize {
        self.channels
    }
    fn frames(&self) -> u64 {
        self.frames
    }
    fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        if frame > self.frames || !output.len().is_multiple_of(self.channels) {
            return Err("Invalid WAV read range".into());
        }
        let count = (output.len() / self.channels).min((self.frames - frame) as usize);
        let sample_bytes = usize::from(self.bits / 8);
        let align = sample_bytes * self.channels;
        self.reader
            .seek(SeekFrom::Start(self.data_offset + frame * align as u64))
            .map_err(|e| e.to_string())?;
        let mut bytes = [0u8; 8192];
        let mut written = 0;
        while written < count {
            let frames = (count - written).min(bytes.len() / align);
            let chunk = &mut bytes[..frames * align];
            self.reader.read_exact(chunk).map_err(|e| e.to_string())?;
            for (dst, sample) in output[written * self.channels..(written + frames) * self.channels]
                .iter_mut()
                .zip(chunk.chunks_exact(sample_bytes))
            {
                *dst = decode_sample(self.encoding, self.bits, sample)?;
            }
            written += frames;
        }
        Ok(count)
    }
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
        samples.push(decode_sample(encoding, bits, sample)?);
    }
    AudioClip::new(rate, channels, samples)
}

pub fn import_wav(path: &Path) -> Result<AudioClip, String> {
    decode_wav(&read_file(path, 128 * 1024 * 1024)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct CountingReader {
        data: std::io::Cursor<Vec<u8>>,
        bytes: Arc<AtomicUsize>,
    }
    impl Read for CountingReader {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            let count = self.data.read(output)?;
            self.bytes.fetch_add(count, Ordering::Relaxed);
            Ok(count)
        }
    }
    impl Seek for CountingReader {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.data.seek(pos)
        }
    }

    #[test]
    fn opening_and_seeking_read_only_requested_pcm() {
        let samples = 1_000_000u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + samples * 2).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend((samples * 2).to_le_bytes());
        wav.resize(44 + samples as usize * 2, 0);
        let count = Arc::new(AtomicUsize::new(0));
        let mut stream = WavStream::new(CountingReader {
            data: std::io::Cursor::new(wav),
            bytes: Arc::clone(&count),
        })
        .unwrap();
        assert!(count.load(Ordering::Relaxed) <= 64);
        assert_eq!(stream.frames(), u64::from(samples));
        let mut output = [1.; 32];
        assert_eq!(stream.read_frames(999_990, &mut output).unwrap(), 10);
        assert_eq!(&output[..10], &[0.; 10]);
        assert!(count.load(Ordering::Relaxed) <= 84);
    }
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
        let mut stream = WavStream::new(std::io::Cursor::new(wav.clone())).unwrap();
        let mut samples = [0.; 2];
        assert_eq!(stream.read_frames(0, &mut samples).unwrap(), 1);
        assert_eq!(samples[0], -1.);
        assert_eq!(stream.read_frames(1, &mut samples).unwrap(), 0);
        assert!(stream.read_frames(2, &mut samples).is_err());
        assert!(WavStream::new(std::io::Cursor::new(&wav[..wav.len() - 1])).is_err());
    }
}
