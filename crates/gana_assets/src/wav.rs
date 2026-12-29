use crate::{read_file, u32_at};
use gana_core::{AudioClip, PcmSource};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let v = bytes.get(offset..offset + 2).ok_or("Truncated WAV")?;
    Ok(u16::from_le_bytes([v[0], v[1]]))
}

fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, String> {
    Ok(u64::from_le_bytes(
        bytes
            .get(offset..offset + 8)
            .ok_or("Truncated WAV")?
            .try_into()
            .unwrap(),
    ))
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

// WAVE channel-mask order. LFE is omitted from the stereo fold-down.
fn channel_mix(channels: usize, mask: u32) -> Result<Option<[[f32; 2]; 8]>, String> {
    if mask == 0 {
        return if channels <= 2 {
            Ok(None)
        } else {
            Err("Multichannel WAV requires an explicit speaker mask".into())
        };
    }
    if mask & !0x7ff != 0 || mask.count_ones() as usize != channels {
        return Err("Unsupported WAV speaker mask".into());
    }
    if (channels == 1 && mask == 4) || (channels == 2 && mask == 3) {
        return Ok(None);
    }
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let weights = [
        [1., 0.],
        [0., 1.],
        [k, k],
        [0., 0.],
        [k, 0.],
        [0., k],
        [k, 0.],
        [0., k],
        [0.5, 0.5],
        [k, 0.],
        [0., k],
    ];
    let mut mix = [[0.; 2]; 8];
    let mut index = 0;
    for (bit, weight) in weights.iter().enumerate() {
        if mask & (1 << bit) != 0 {
            mix[index] = *weight;
            index += 1;
        }
    }
    let peak = (0..2)
        .map(|side| mix[..channels].iter().map(|w| w[side]).sum::<f32>())
        .fold(1., f32::max);
    for weight in &mut mix[..channels] {
        weight[0] /= peak;
        weight[1] /= peak;
    }
    Ok(Some(mix))
}

/// Seekable RIFF PCM or float WAV reader. Opening scans chunk headers only.
pub struct WavStream<R> {
    reader: R,
    encoding: u16,
    bits: u16,
    channels: usize,
    source_channels: usize,
    mix: Option<[[f32; 2]; 8]>,
    rate: u32,
    data_offset: u64,
    frames: u64,
}

impl<R: Read + Seek> WavStream<R> {
    pub fn new(mut reader: R) -> Result<Self, String> {
        let mut header = [0; 12];
        reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        reader.read_exact(&mut header).map_err(|e| e.to_string())?;
        let rf64 = &header[..4] == b"RF64";
        if (!rf64 && &header[..4] != b"RIFF") || &header[8..] != b"WAVE" {
            return Err("Invalid RIFF WAVE header".into());
        }
        let length = reader.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        let mut data_size = None;
        let end = if rf64 {
            if u32_at(&header, 4)? != u32::MAX {
                return Err("Invalid RF64 size marker".into());
            }
            reader
                .seek(SeekFrom::Start(12))
                .map_err(|e| e.to_string())?;
            let mut chunk = [0; 8];
            reader.read_exact(&mut chunk).map_err(|e| e.to_string())?;
            if &chunk[..4] != b"ds64" || u32_at(&chunk, 4)? < 28 {
                return Err("RF64 requires a leading ds64 chunk".into());
            }
            let size = u32_at(&chunk, 4)?;
            let mut ds = [0; 28];
            reader.read_exact(&mut ds).map_err(|e| e.to_string())?;
            let table_bytes = u64::from(u32_at(&ds, 24)?) * 12;
            if 28 + table_bytes > u64::from(size) {
                return Err("Invalid RF64 size table".into());
            }
            data_size = Some(u64_at(&ds, 8)?);
            u64_at(&ds, 0)?.checked_add(8).ok_or("RF64 size overflow")?
        } else {
            u64::from(u32_at(&header, 4)?) + 8
        };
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
            let size32 = u32_at(&chunk, 4)?;
            let size = if rf64 && size32 == u32::MAX {
                if &chunk[..4] != b"data" {
                    return Err("RF64 extended chunk sizes other than data are unsupported".into());
                }
                data_size.ok_or("Missing RF64 data size")?
            } else {
                u64::from(size32)
            };
            let start = cursor + 8;
            let stop = start.checked_add(size).ok_or("WAV chunk size overflow")?;
            cursor = stop.checked_add(size & 1).ok_or("WAV padding overflow")?;
            if cursor > end {
                return Err("WAV chunk exceeds container".into());
            }
            match &chunk[..4] {
                b"fmt " => {
                    if format.is_some() || size < 16 {
                        return Err("Invalid WAV format chunk".into());
                    }
                    let mut fmt = [0; 40];
                    reader
                        .read_exact(&mut fmt[..16])
                        .map_err(|e| e.to_string())?;
                    if u16_at(&fmt, 0)? == 0xfffe {
                        if size < 40 {
                            return Err("Truncated extensible WAV format".into());
                        }
                        reader
                            .read_exact(&mut fmt[16..])
                            .map_err(|e| e.to_string())?;
                    }
                    format = Some(fmt);
                }
                b"data" if data.is_some() => return Err("Multiple WAV data chunks".into()),
                b"data" => {
                    if rf64 && data_size != Some(size) {
                        return Err("RF64 data size mismatch".into());
                    }
                    data = Some((start, size));
                }
                _ => {}
            }
        }
        let fmt = format.ok_or("Missing WAV format")?;
        let (data_offset, size) = data.ok_or("Missing WAV data")?;
        let mut encoding = u16_at(&fmt, 0)?;
        let source_channels = usize::from(u16_at(&fmt, 2)?);
        let mut mask = 0;
        if encoding == 0xfffe {
            if u16_at(&fmt, 16)? < 22
                || u16_at(&fmt, 18)? != u16_at(&fmt, 14)?
                || fmt[26..40] != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
            {
                return Err("Unsupported extensible WAV format".into());
            }
            encoding = u16_at(&fmt, 24)?;
            mask = u32_at(&fmt, 20)?;
        }
        let rate = u32_at(&fmt, 4)?;
        let byte_rate = u32_at(&fmt, 8)?;
        let align = u16_at(&fmt, 12)?;
        let bits = u16_at(&fmt, 14)?;
        if !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
            || !(1..=8).contains(&source_channels)
            || !(8_000..=192_000).contains(&rate)
        {
            return Err("Unsupported WAV encoding".into());
        }
        let mix = channel_mix(source_channels, mask)?;
        let channels = if mix.is_some() { 2 } else { source_channels };
        if usize::from(align) != usize::from(bits / 8) * source_channels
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
            source_channels,
            mix,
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

impl<R: Read + Seek> WavStream<R> {
    fn read_pcm(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        if frame > self.frames || !output.len().is_multiple_of(self.channels) {
            return Err("Invalid WAV read range".into());
        }
        let count = (output.len() / self.channels).min((self.frames - frame) as usize);
        let sample_bytes = usize::from(self.bits / 8);
        let align = sample_bytes * self.source_channels;
        self.reader
            .seek(SeekFrom::Start(self.data_offset + frame * align as u64))
            .map_err(|e| e.to_string())?;
        let mut bytes = [0u8; 8192];
        let mut written = 0;
        while written < count {
            let frames = (count - written).min(bytes.len() / align);
            let chunk = &mut bytes[..frames * align];
            self.reader.read_exact(chunk).map_err(|e| e.to_string())?;
            for (dst, input) in output[written * self.channels..(written + frames) * self.channels]
                .chunks_exact_mut(self.channels)
                .zip(chunk.chunks_exact(align))
            {
                if let Some(mix) = &self.mix {
                    let mut stereo = [0.; 2];
                    for (index, sample) in input.chunks_exact(sample_bytes).enumerate() {
                        let value = decode_sample(self.encoding, self.bits, sample)?;
                        stereo[0] += value * mix[index][0];
                        stereo[1] += value * mix[index][1];
                    }
                    dst.copy_from_slice(&stereo.map(|v| v.clamp(-1., 1.)));
                } else {
                    for (value, sample) in dst.iter_mut().zip(input.chunks_exact(sample_bytes)) {
                        *value = decode_sample(self.encoding, self.bits, sample)?;
                    }
                }
            }
            written += frames;
        }
        Ok(count)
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
        self.read_pcm(frame, output)
    }
}

/// Decode RIFF WAVE PCM and IEEE float samples, folding mapped surround to stereo.
pub fn decode_wav(bytes: &[u8]) -> Result<AudioClip, String> {
    let mut stream = WavStream::new(std::io::Cursor::new(bytes))?;
    let count = stream
        .frames
        .checked_mul(stream.channels as u64)
        .ok_or("WAV size overflow")?;
    if count > 64 * 1024 * 1024 {
        return Err("Resident WAV is too large; use WavStream".into());
    }
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(count as usize)
        .map_err(|_| "Insufficient WAV memory")?;
    samples.resize(count as usize, 0.);
    stream.read_pcm(0, &mut samples)?;
    AudioClip::new(stream.rate, stream.channels as u16, samples)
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

    fn surround(mask: u32, samples: &[i16]) -> Vec<u8> {
        let channels = samples.len() as u16;
        let align = channels * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((60u32 + u32::from(align)).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(40u32.to_le_bytes());
        wav.extend(0xfffeu16.to_le_bytes());
        wav.extend(channels.to_le_bytes());
        wav.extend(48_000u32.to_le_bytes());
        wav.extend((48_000 * u32::from(align)).to_le_bytes());
        wav.extend(align.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(22u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(mask.to_le_bytes());
        wav.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        wav.extend(b"data");
        wav.extend(u32::from(align).to_le_bytes());
        for sample in samples {
            wav.extend(sample.to_le_bytes());
        }
        wav
    }

    #[test]
    fn mapped_surround_routes_channels_and_matches_resident_decode() {
        for mask in [0x3fu32, 0x63f] {
            let channels = mask.count_ones() as usize;
            for channel in 0..channels {
                let mut input = vec![0; channels];
                input[channel] = 16384;
                let wav = surround(mask, &input);
                let clip = decode_wav(&wav).unwrap();
                let mut stream = WavStream::new(std::io::Cursor::new(wav)).unwrap();
                let mut stereo = [0.; 2];
                assert_eq!(stream.read_frames(0, &mut stereo).unwrap(), 1);
                assert_eq!(clip.channels(), 2);
                assert_eq!(clip.samples(), stereo);
                let bit = (0..11)
                    .filter(|bit| mask & (1 << bit) != 0)
                    .nth(channel)
                    .unwrap();
                match bit {
                    0 | 4 | 9 => assert!(stereo[0] > 0. && stereo[1] == 0.),
                    1 | 5 | 10 => assert!(stereo[1] > 0. && stereo[0] == 0.),
                    3 => assert_eq!(stereo, [0., 0.]),
                    _ => assert!(stereo[0] > 0. && stereo[1] > 0.),
                }
            }
            let clip = decode_wav(&surround(mask, &vec![i16::MIN; channels])).unwrap();
            assert!(clip.samples().iter().all(|s| (-1. ..=1.).contains(s)));
        }
    }

    #[test]
    fn rejects_ambiguous_or_malformed_surround_formats() {
        assert!(decode_wav(&surround(0, &[0; 6])).is_err());
        assert!(decode_wav(&surround(3, &[0; 6])).is_err());
        assert!(decode_wav(&surround(0x803, &[0; 3])).is_err());
        let mut wav = surround(0x3f, &[0; 6]);
        wav[39] ^= 1;
        assert!(decode_wav(&wav).is_err());
        wav[39] ^= 1;
        wav[38] ^= 1;
        assert!(decode_wav(&wav).is_err());
    }

    struct SparseWave {
        header: Vec<u8>,
        position: u64,
        length: u64,
        read_bytes: u64,
    }

    impl Read for SparseWave {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            let count =
                (self.length.saturating_sub(self.position)).min(output.len() as u64) as usize;
            output[..count].fill(0);
            if self.position < self.header.len() as u64 {
                let start = self.position as usize;
                let size = count.min(self.header.len() - start);
                output[..size].copy_from_slice(&self.header[start..start + size]);
            }
            self.position += count as u64;
            self.read_bytes += count as u64;
            Ok(count)
        }
    }

    impl Seek for SparseWave {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            let next = match pos {
                SeekFrom::Start(n) => i128::from(n),
                SeekFrom::End(n) => i128::from(self.length) + i128::from(n),
                SeekFrom::Current(n) => i128::from(self.position) + i128::from(n),
            };
            self.position = u64::try_from(next).map_err(|_| std::io::ErrorKind::InvalidInput)?;
            Ok(self.position)
        }
    }

    #[test]
    fn rf64_seeks_beyond_four_gib_without_reading_the_file() {
        let data_size = 4_294_967_304u64;
        let mut header = b"RF64".to_vec();
        header.extend(u32::MAX.to_le_bytes());
        header.extend(b"WAVEds64");
        header.extend(28u32.to_le_bytes());
        header.extend((72 + data_size).to_le_bytes());
        header.extend(data_size.to_le_bytes());
        header.extend((data_size / 2).to_le_bytes());
        header.extend(0u32.to_le_bytes());
        header.extend(b"fmt ");
        header.extend(16u32.to_le_bytes());
        header.extend(1u16.to_le_bytes());
        header.extend(1u16.to_le_bytes());
        header.extend(48_000u32.to_le_bytes());
        header.extend(96_000u32.to_le_bytes());
        header.extend(2u16.to_le_bytes());
        header.extend(16u16.to_le_bytes());
        header.extend(b"data");
        header.extend(u32::MAX.to_le_bytes());
        assert_eq!(header.len(), 80);
        let mut stream = WavStream::new(SparseWave {
            header: header.clone(),
            position: 0,
            length: 80 + data_size,
            read_bytes: 0,
        })
        .unwrap();
        let mut output = [1.; 4];
        assert_eq!(stream.read_pcm(data_size / 2 - 3, &mut output).unwrap(), 3);
        assert_eq!(&output[..3], &[0.; 3]);
        assert!(stream.reader.read_bytes < 128);
        header[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(WavStream::new(SparseWave {
            header,
            position: 0,
            length: 80 + data_size,
            read_bytes: 0,
        })
        .is_err());
    }

    #[test]
    #[ignore = "run in release mode for the synthetic surround decode benchmark"]
    fn benchmark_surround_stream() {
        let frame = surround(0x63f, &[8192; 8]);
        let frames = 1_000_000usize;
        let mut wav = frame[..68].to_vec();
        for _ in 0..frames {
            wav.extend_from_slice(&frame[68..]);
        }
        let riff_size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
        wav[64..68].copy_from_slice(&((frames * 16) as u32).to_le_bytes());
        let mut timings = Vec::new();
        for _ in 0..5 {
            let mut stream = WavStream::new(std::io::Cursor::new(&wav)).unwrap();
            let mut output = [0.; 8192];
            let start = std::time::Instant::now();
            let mut position = 0;
            while position < frames as u64 {
                let read = stream.read_pcm(position, &mut output).unwrap();
                position += read as u64;
                std::hint::black_box(&output[..read * 2]);
            }
            timings.push(start.elapsed().as_secs_f64() * 1000.);
        }
        timings.sort_by(f64::total_cmp);
        eprintln!(
            "1M frames 7.1 to stereo, 5 runs, median {:.2} ms",
            timings[2]
        );
    }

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
