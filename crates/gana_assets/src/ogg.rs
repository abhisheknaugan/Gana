use gana_core::{AudioClip, PcmSource};
use lewton::{inside_ogg::OggStreamReader, samples::InterleavedSamples};
use std::{
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
};

/// Seekable Vorbis decoder with a single decoded packet resident during playback.
pub struct VorbisStream<R: Read + Seek> {
    reader: Option<OggStreamReader<R>>,
    rate: u32,
    channels: usize,
    frames: u64,
    serial: u32,
    position: u64,
    pending: Vec<f32>,
    offset: usize,
}

impl<R: Read + Seek> VorbisStream<R> {
    pub fn new(input: R) -> Result<Self, String> {
        let reader =
            OggStreamReader::new(input).map_err(|e| format!("Invalid Ogg Vorbis header: {e:?}"))?;
        let rate = reader.ident_hdr.audio_sample_rate;
        let channels = usize::from(reader.ident_hdr.audio_channels);
        let serial = reader.stream_serial();
        if !(1..=2).contains(&channels) || !(8_000..=192_000).contains(&rate) {
            return Err("Unsupported Ogg Vorbis channel count or sample rate".into());
        }
        // An Ogg page is at most 27 + 255 + 255 * 255 bytes long.
        let mut packets = reader.into_inner();
        let length = packets
            .seek_bytes(SeekFrom::End(0))
            .map_err(|e| e.to_string())?;
        packets
            .seek_bytes(SeekFrom::Start(length.saturating_sub(65_307)))
            .map_err(|e| e.to_string())?;
        let mut end = None;
        while let Some(packet) = packets
            .read_packet()
            .map_err(|e| format!("Invalid Ogg page: {e:?}"))?
        {
            if packet.stream_serial() != serial {
                return Err("Chained or multiplexed Ogg streams are unsupported".into());
            }
            if packet.last_in_stream() {
                if end.is_some() {
                    return Err("Chained Ogg streams are unsupported".into());
                }
                end = Some(packet.absgp_page());
            }
        }
        let frames = end
            .filter(|n| *n > 0 && *n <= (1u64 << 53))
            .ok_or("Missing or invalid Ogg end granule")?;
        let mut input = packets.into_inner();
        input.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let reader =
            OggStreamReader::new(input).map_err(|e| format!("Invalid Ogg Vorbis header: {e:?}"))?;
        Ok(Self {
            reader: Some(reader),
            rate,
            channels,
            frames,
            serial,
            position: 0,
            pending: Vec::new(),
            offset: 0,
        })
    }

    fn rewind(&mut self) -> Result<(), String> {
        let mut input = self
            .reader
            .take()
            .ok_or("Ogg reader unavailable")?
            .into_inner()
            .into_inner();
        input.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let reader =
            OggStreamReader::new(input).map_err(|e| format!("Invalid Ogg Vorbis header: {e:?}"))?;
        if reader.stream_serial() != self.serial
            || usize::from(reader.ident_hdr.audio_channels) != self.channels
            || reader.ident_hdr.audio_sample_rate != self.rate
        {
            return Err("Ogg stream changed while playing".into());
        }
        self.reader = Some(reader);
        self.position = 0;
        self.pending.clear();
        self.offset = 0;
        Ok(())
    }

    fn packet(&mut self) -> Result<Option<Vec<f32>>, String> {
        let reader = self.reader.as_mut().ok_or("Ogg reader unavailable")?;
        let packet = reader
            .read_dec_packet_generic::<InterleavedSamples<f32>>()
            .map_err(|e| format!("Invalid Ogg Vorbis packet: {e:?}"))?;
        if reader.stream_serial() != self.serial {
            return Err("Chained Ogg streams are unsupported".into());
        }
        let Some(mut packet) = packet else {
            return Ok(None);
        };
        if packet.channel_count != self.channels
            || !packet.samples.len().is_multiple_of(self.channels)
            || packet.samples.iter().any(|v| !v.is_finite())
        {
            return Err("Invalid Ogg Vorbis samples".into());
        }
        for sample in &mut packet.samples {
            *sample = sample.clamp(-1., 1.);
        }
        Ok(Some(packet.samples))
    }

    fn seek_page(&mut self, frame: u64) -> Result<bool, String> {
        let preroll = u64::from(self.rate).max(65_536);
        if frame <= preroll {
            return Ok(false);
        }
        self.reader
            .as_mut()
            .ok_or("Ogg reader unavailable")?
            .seek_absgp_pg(frame - preroll)
            .map_err(|e| format!("Ogg page seek failed: {e:?}"))?;
        let mut page = Vec::new();
        loop {
            let Some(packet) = self.packet()? else {
                return Ok(false);
            };
            if page.len().saturating_add(packet.len()) > 4 * 1024 * 1024 {
                return Err("Ogg page exceeds decoded seek buffer".into());
            }
            page.extend(packet);
            if let Some(end) = self.reader.as_ref().and_then(|r| r.get_last_absgp()) {
                let count = (page.len() / self.channels) as u64;
                // The final page can be trimmed using a preceding granule only.
                if end == self.frames || count > end || end - count > frame {
                    return Ok(false);
                }
                self.position = end - count;
                self.pending = page;
                self.offset = 0;
                return Ok(true);
            }
        }
    }

    fn read_pcm(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        if frame > self.frames || !output.len().is_multiple_of(self.channels) {
            return Err("Invalid Ogg read range".into());
        }
        if frame == self.frames || output.is_empty() {
            return Ok(0);
        }
        if frame != self.position {
            let seeked = if frame > self.position && frame - self.position <= u64::from(self.rate) {
                true
            } else {
                self.seek_page(frame).unwrap_or(false)
            };
            if !seeked || self.position > frame {
                self.rewind()?;
            }
        }
        let count = (output.len() / self.channels).min((self.frames - frame) as usize);
        let mut written = 0;
        while self.position < frame || written < count {
            if self.offset == self.pending.len() {
                self.pending = self.packet()?.ok_or("Truncated Ogg Vorbis stream")?;
                self.offset = 0;
                if self.pending.is_empty() {
                    continue;
                }
            }
            let available = (self.pending.len() - self.offset) / self.channels;
            let skip = frame.saturating_sub(self.position).min(available as u64) as usize;
            self.position += skip as u64;
            self.offset += skip * self.channels;
            if self.position < frame {
                continue;
            }
            let take = (available - skip).min(count - written);
            let size = take * self.channels;
            output[written * self.channels..written * self.channels + size]
                .copy_from_slice(&self.pending[self.offset..self.offset + size]);
            self.offset += size;
            self.position += take as u64;
            written += take;
        }
        Ok(count)
    }
}

impl VorbisStream<std::fs::File> {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::new(std::fs::File::open(path).map_err(|e| e.to_string())?)
    }
}

impl<R: Read + Seek + Send + 'static> PcmSource for VorbisStream<R> {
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

/// Decode a mono or stereo Ogg Vorbis stream to interleaved PCM.
pub fn decode_ogg(bytes: &[u8]) -> Result<AudioClip, String> {
    let mut reader = OggStreamReader::new(Cursor::new(bytes))
        .map_err(|error| format!("Invalid Ogg Vorbis header: {error:?}"))?;
    let channels = u16::from(reader.ident_hdr.audio_channels);
    let rate = reader.ident_hdr.audio_sample_rate;
    if !(1..=2).contains(&channels) || !(8_000..=192_000).contains(&rate) {
        return Err("Unsupported Ogg Vorbis channel count or sample rate".into());
    }
    let serial = reader.stream_serial();
    let mut samples = Vec::new();
    while let Some(packet) = reader
        .read_dec_packet_generic::<InterleavedSamples<f32>>()
        .map_err(|error| format!("Invalid Ogg Vorbis packet: {error:?}"))?
    {
        if reader.stream_serial() != serial || packet.channel_count != usize::from(channels) {
            return Err("Chained Ogg streams are unsupported".into());
        }
        if packet.samples.len() > (64 * 1024 * 1024usize).saturating_sub(samples.len()) {
            return Err("Decoded audio exceeds the PCM sample limit".into());
        }
        if packet.samples.iter().any(|sample| !sample.is_finite()) {
            return Err("Non-finite Ogg Vorbis sample".into());
        }
        samples.extend(
            packet
                .samples
                .into_iter()
                .map(|sample| sample.clamp(-1., 1.)),
        );
    }
    AudioClip::new(rate, channels, samples)
}

pub fn import_ogg(path: &Path) -> Result<AudioClip, String> {
    decode_ogg(&crate::read_file(path, 128 * 1024 * 1024)?)
}

/// Import an audio source using its supported extension.
pub fn import_audio(path: &Path) -> Result<AudioClip, String> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("wav") => crate::import_wav(path),
        Some("ogg" | "oga") => import_ogg(path),
        _ => Err("Supported audio formats are WAV and Ogg Vorbis".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct CountedReader {
        input: Cursor<&'static [u8]>,
        bytes_read: Arc<AtomicUsize>,
    }
    impl Read for CountedReader {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            let count = self.input.read(output)?;
            self.bytes_read.fetch_add(count, Ordering::Relaxed);
            Ok(count)
        }
    }
    impl Seek for CountedReader {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.input.seek(position)
        }
    }

    #[test]
    fn opening_and_reading_do_not_load_the_entire_compressed_file() {
        let bytes = include_bytes!("../../../examples/assets/audio-stream-test.ogg");
        let bytes_read = Arc::new(AtomicUsize::new(0));
        let input = CountedReader {
            input: Cursor::new(bytes.as_slice()),
            bytes_read: bytes_read.clone(),
        };
        let mut stream = VorbisStream::new(input).unwrap();
        let mut samples = [0.; 256];
        assert_eq!(stream.read_frames(0, &mut samples).unwrap(), 128);
        assert!(bytes_read.load(Ordering::Relaxed) < bytes.len());
    }

    #[test]
    fn streaming_and_page_seeks_match_reference_decode() {
        let bytes = include_bytes!("../../../examples/assets/audio-stream-test.ogg");
        let reference = decode_ogg(bytes).unwrap();
        let mut stream = VorbisStream::new(Cursor::new(bytes.as_slice())).unwrap();
        assert_eq!(stream.frames(), reference.frames() as u64);
        let channels = reference.channels();
        let mut output = vec![0.; 4096 * channels];
        for frame in [
            0, 500, 4000, 400_000, 80_000, 650_000, 700_000, 190_000, 0, 32_000,
        ] {
            let count = stream.read_frames(frame, &mut output).unwrap();
            let expected = &reference.samples()
                [frame as usize * channels..(frame as usize + count) * channels];
            let error = output[..count * channels]
                .iter()
                .zip(expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0., f32::max);
            assert!(error < 1e-5, "seek {frame} maximum error {error}");
        }
        assert!(stream
            .read_frames(stream.frames() + 1, &mut output)
            .is_err());
        assert_eq!(stream.read_frames(stream.frames(), &mut output).unwrap(), 0);
    }

    #[test]
    fn randomized_seeks_match_decoded_samples() {
        let bytes = include_bytes!("../../../examples/assets/audio-stream-test.ogg");
        let reference = decode_ogg(bytes).unwrap();
        let mut stream = VorbisStream::new(Cursor::new(bytes.as_slice())).unwrap();
        let mut seed = 42u64;
        let mut output = [0.; 254];
        for _ in 0..32 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let frame = seed % stream.frames();
            let count = stream.read_frames(frame, &mut output).unwrap();
            let start = frame as usize * 2;
            let error = output[..count * 2]
                .iter()
                .zip(&reference.samples()[start..start + count * 2])
                .map(|(a, b)| (a - b).abs())
                .fold(0., f32::max);
            assert!(error < 1e-5, "seek {frame} maximum error {error}");
        }
    }

    #[test]
    fn rejects_truncated_and_chained_streams() {
        let bytes = include_bytes!("../../../examples/assets/audio-tone.ogg");
        assert!(VorbisStream::new(Cursor::new(&bytes[..bytes.len() - 8])).is_err());
        let mut chained = bytes.to_vec();
        chained.extend_from_slice(bytes);
        assert!(VorbisStream::new(Cursor::new(chained)).is_err());
    }

    #[test]
    #[ignore = "release benchmark"]
    fn benchmark_vorbis_stream() {
        let bytes = include_bytes!("../../../examples/assets/audio-stream-test.ogg");
        let mut sequential = Vec::new();
        let mut random = Vec::new();
        for _ in 0..5 {
            let mut stream = VorbisStream::new(Cursor::new(bytes.as_slice())).unwrap();
            let mut output = [0.; 8192];
            let start = std::time::Instant::now();
            let mut frame = 0;
            while frame < stream.frames() {
                frame += stream.read_frames(frame, &mut output).unwrap() as u64;
                std::hint::black_box(&output);
            }
            sequential.push(start.elapsed());
            let start = std::time::Instant::now();
            for i in 0..32 {
                let frame = (i * 104_729 + 80_000) % stream.frames();
                stream.read_frames(frame, &mut output[..256]).unwrap();
                std::hint::black_box(&output);
            }
            random.push(start.elapsed());
        }
        sequential.sort();
        random.sort();
        eprintln!(
            "15 s stereo sequential median {:?}, 32 seeks median {:?}",
            sequential[2], random[2]
        );
    }

    #[test]
    fn decodes_generated_tone_and_routes_file_import() {
        let bytes = include_bytes!("../../../examples/assets/audio-tone.ogg");
        let clip = decode_ogg(bytes).unwrap();
        assert_eq!(clip.sample_rate(), 24_000);
        assert_eq!(clip.channels(), 1);
        assert!((clip.duration() - 0.25).abs() < 0.02);
        assert!(clip.samples().iter().any(|v| v.abs() > 0.01));
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/audio-tone.ogg");
        assert_eq!(import_audio(&path).unwrap(), clip);
        assert!(decode_ogg(&bytes[..20]).is_err());
    }

    #[test]
    fn rejects_invalid_streams_and_extensions() {
        assert!(decode_ogg(b"OggS").is_err());
        assert!(decode_ogg(b"not audio").is_err());
        assert!(import_audio(Path::new("missing.mp3")).is_err());
    }
}
