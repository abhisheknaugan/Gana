use gana_core::AudioClip;
use lewton::{inside_ogg::OggStreamReader, samples::InterleavedSamples};
use std::{io::Cursor, path::Path};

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
