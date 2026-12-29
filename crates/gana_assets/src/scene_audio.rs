//! Portable, independently stored scene audio products.
use crate::{VorbisStream, WavStream};
use gana_core::{AudioStreamReference, PcmSource, Scene};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

fn source_path(reference: &AudioStreamReference, roots: &[&Path]) -> Result<PathBuf, String> {
    reference.validate()?;
    roots
        .iter()
        .find_map(|root| {
            let root = root.canonicalize().ok()?;
            let path = root.join(&reference.path).canonicalize().ok()?;
            (path.starts_with(&root) && path.is_file()).then_some(path)
        })
        .ok_or_else(|| format!("Missing audio stream {}", reference.path))
}

enum Decoder {
    Wav(WavStream<std::fs::File>),
    Vorbis(Box<VorbisStream<std::fs::File>>),
}

impl PcmSource for Decoder {
    fn sample_rate(&self) -> u32 {
        match self {
            Self::Wav(s) => s.sample_rate(),
            Self::Vorbis(s) => s.sample_rate(),
        }
    }
    fn channels(&self) -> usize {
        match self {
            Self::Wav(s) => s.channels(),
            Self::Vorbis(s) => s.channels(),
        }
    }
    fn frames(&self) -> u64 {
        match self {
            Self::Wav(s) => s.frames(),
            Self::Vorbis(s) => s.frames(),
        }
    }
    fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        match self {
            Self::Wav(s) => s.read_frames(frame, output),
            Self::Vorbis(s) => s.read_frames(frame, output),
        }
    }
}

/// A file-backed audio source used by scene playback and editor previews.
pub struct SceneAudioSource {
    decoder: Decoder,
    verification: Option<(PathBuf, [u8; 32])>,
}

fn decoder_from_file(path: &Path, file: std::fs::File) -> Result<Decoder, String> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("wav") => WavStream::new(file).map(Decoder::Wav),
        Some("ogg" | "oga") => VorbisStream::new(file).map(Box::new).map(Decoder::Vorbis),
        _ => Err("Supported audio formats are WAV and Ogg Vorbis".into()),
    }
}

pub fn open_audio_stream(path: &Path) -> Result<SceneAudioSource, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    Ok(SceneAudioSource {
        decoder: decoder_from_file(path, file)?,
        verification: None,
    })
}

fn fingerprint(path: &Path) -> Result<[u8; 32], String> {
    crate::AssetRegistry::file_fingerprint(path)
}

impl PcmSource for SceneAudioSource {
    fn sample_rate(&self) -> u32 {
        self.decoder.sample_rate()
    }
    fn channels(&self) -> usize {
        self.decoder.channels()
    }
    fn frames(&self) -> u64 {
        self.decoder.frames()
    }
    fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        if let Some((path, expected)) = &self.verification {
            // Playback reads run on the audio worker. Verify the same handle
            // subsequently used by the decoder, then retain it for playback.
            let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let actual = crate::digest::digest_reader(std::io::BufReader::new(&mut file))
                .map_err(|e| e.to_string())?;
            if &actual != expected {
                return Err(format!(
                    "Audio stream fingerprint changed: {}",
                    path.display()
                ));
            }
            file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            let decoder = decoder_from_file(path, file)?;
            if decoder.sample_rate() != self.decoder.sample_rate()
                || decoder.channels() != self.decoder.channels()
                || decoder.frames() != self.decoder.frames()
            {
                return Err("Audio stream metadata changed during verification".into());
            }
            self.decoder = decoder;
            self.verification = None;
        }
        self.decoder.read_frames(frame, output)
    }
}

pub fn open_scene_audio_stream(
    reference: &AudioStreamReference,
    roots: &[&Path],
) -> Result<SceneAudioSource, String> {
    let path = source_path(reference, roots)?;
    let mut stream = open_audio_stream(&path)?;
    if stream.sample_rate() != reference.sample_rate
        || stream.channels() != usize::from(reference.channels)
        || stream.frames() != reference.frames
    {
        return Err(format!("Audio stream metadata changed: {}", reference.path));
    }
    stream.verification = reference.fingerprint.map(|hash| (path, hash));
    Ok(stream)
}

fn verify_product(path: &Path, reference: &AudioStreamReference) -> Result<(), String> {
    if let Some(expected) = reference.fingerprint {
        if fingerprint(path)? != expected {
            return Err(format!(
                "Audio stream fingerprint changed: {}",
                reference.path
            ));
        }
    }
    Ok(())
}

fn destination_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let mut path = root.canonicalize().map_err(|e| e.to_string())?;
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_some() {
            match std::fs::create_dir(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if !std::fs::symlink_metadata(&path)
                        .map_err(|e| e.to_string())?
                        .file_type()
                        .is_dir()
                    {
                        return Err("Audio destination contains a non-directory".into());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    Ok(path)
}

fn identical(a: &Path, b: &Path) -> Result<bool, String> {
    let mut a = std::fs::File::open(a).map_err(|e| e.to_string())?;
    let mut b = std::fs::File::open(b).map_err(|e| e.to_string())?;
    if a.metadata().map_err(|e| e.to_string())?.len()
        != b.metadata().map_err(|e| e.to_string())?.len()
    {
        return Ok(false);
    }
    let mut left = [0; 65536];
    let mut right = [0; 65536];
    loop {
        let n = a.read(&mut left).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..n]).map_err(|e| e.to_string())?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

/// Copy referenced streams before publishing a scene or package. Existing products
/// must match byte for byte and are never overwritten.
pub fn copy_scene_audio_streams(
    scene: &Scene,
    roots: &[&Path],
    destination: &Path,
) -> Result<(), String> {
    scene.validate_audio()?;
    for reference in scene
        .audio_clips
        .iter()
        .filter_map(|c| c.clip.stream_reference())
    {
        let source = source_path(reference, roots)?;
        open_scene_audio_stream(reference, roots)?;
        let target = destination_path(destination, &reference.path)?;
        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if !meta.file_type().is_file()
                || (target.canonicalize().ok().as_ref() != Some(&source)
                    && !identical(&source, &target)?)
            {
                return Err(format!(
                    "Audio destination conflicts with {}",
                    reference.path
                ));
            }
            verify_product(&target, reference)?;
            continue;
        }
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| e.to_string())?;
        let result: Result<(), String> = (|| {
            let mut input = std::fs::File::open(&source).map_err(|e| e.to_string())?;
            std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
            output.flush().map_err(|e| e.to_string())?;
            verify_product(&target, reference)?;
            Ok(())
        })();
        drop(output);
        if result.is_err() {
            let _ = std::fs::remove_file(&target);
        }
        result?;
    }
    Ok(())
}

/// Import audio into a saved project's audio folder without decoding its samples.
pub fn stage_scene_audio_stream(
    source: &Path,
    root: &Path,
) -> Result<AudioStreamReference, String> {
    let stream = open_audio_stream(source)?;
    if let (Ok(root_path), Ok(source_path)) = (root.canonicalize(), source.canonicalize()) {
        if let Ok(relative) = source_path.strip_prefix(root_path) {
            let parts: Option<Vec<_>> = relative
                .components()
                .map(|part| match part {
                    std::path::Component::Normal(name) => name.to_str(),
                    _ => None,
                })
                .collect();
            if let Some(parts) = parts {
                let reference = AudioStreamReference {
                    path: parts.join("/"),
                    sample_rate: stream.sample_rate(),
                    channels: stream.channels() as u16,
                    frames: stream.frames(),
                    fingerprint: Some(fingerprint(&source_path)?),
                };
                if reference.validate().is_ok() {
                    return Ok(reference);
                }
            }
        }
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Missing audio extension")?
        .to_ascii_lowercase();
    let mut reference = AudioStreamReference {
        path: format!("audio/stream-{}-{nonce}.{extension}", std::process::id()),
        sample_rate: stream.sample_rate(),
        channels: stream.channels() as u16,
        frames: stream.frames(),
        fingerprint: None,
    };
    reference.validate()?;
    let target = destination_path(root, &reference.path)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| e.to_string())?;
    let result: Result<(), String> = (|| {
        let mut input = std::fs::File::open(source).map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        output.flush().map_err(|e| e.to_string())?;
        open_scene_audio_stream(&reference, &[root])?;
        reference.fingerprint = Some(fingerprint(&target)?);
        Ok(())
    })();
    drop(output);
    if result.is_err() {
        let _ = std::fs::remove_file(&target);
    }
    result?;
    Ok(reference)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AudioClip, AudioEmitter, SceneAudioClip, SceneObject};

    #[test]
    #[ignore = "release benchmark"]
    fn benchmark_audio_fingerprint() {
        let bytes = vec![0x5a; 64 * 1024 * 1024];
        let mut times = Vec::new();
        for _ in 0..5 {
            let start = std::time::Instant::now();
            std::hint::black_box(
                crate::digest::digest_reader(std::io::Cursor::new(&bytes)).unwrap(),
            );
            times.push(start.elapsed());
        }
        times.sort();
        eprintln!("64 MiB SHA-256 median {:?}", times[2]);
    }

    #[test]
    fn compressed_stream_survives_bundle_and_source_removal() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-ogg-assets-{}-{nonce}", std::process::id()));
        let project = root.join("project");
        let bundle = root.join("bundle");
        std::fs::create_dir_all(&project).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/assets/audio-stream-test.ogg");
        let reference = stage_scene_audio_stream(&source, &project).unwrap();
        assert!(reference.path.ends_with(".ogg"));
        assert_eq!(
            stage_scene_audio_stream(&project.join(&reference.path), &project).unwrap(),
            reference
        );
        let mut scene = Scene::default();
        scene.audio_clips.push(SceneAudioClip {
            id: 1,
            clip: AudioClip::from_stream(reference.clone()).unwrap(),
        });
        crate::save_bundle_with_virtual_textures(&bundle, &scene, &[&project]).unwrap();
        std::fs::remove_dir_all(&project).unwrap();
        let restored = gana_core::scene_io::load_bundle(&bundle).unwrap();
        assert_eq!(restored.audio_clips, scene.audio_clips);
        let mut stream = open_scene_audio_stream(&reference, &[&bundle]).unwrap();
        let decoded = crate::decode_ogg(&std::fs::read(source).unwrap()).unwrap();
        let mut samples = [0.; 512];
        let count = stream.read_frames(400_000, &mut samples).unwrap();
        assert_eq!(
            &samples[..count * 2],
            &decoded.samples()[800_000..800_000 + count * 2]
        );
        let mut wrong = reference;
        wrong.sample_rate += 1;
        assert!(open_scene_audio_stream(&wrong, &[&bundle]).is_err());
        drop(stream);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stage_copy_reopen_and_reject_conflicts() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("gana-stream-assets-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let project = root.join("project");
        let package = root.join("package");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&package).unwrap();
        let source = root.join("input.wav");
        let mut wav = b"RIFF".to_vec();
        wav.extend(40u32.to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(4u32.to_le_bytes());
        wav.extend([0, 0, 0, 64]);
        std::fs::write(&source, &wav).unwrap();
        let reference = stage_scene_audio_stream(&source, &project).unwrap();
        assert_eq!(
            stage_scene_audio_stream(&project.join(&reference.path), &project).unwrap(),
            reference
        );
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Speaker".into(),
            transform: Default::default(),
        });
        scene.audio_clips.push(SceneAudioClip {
            id: 2,
            clip: AudioClip::from_stream(reference.clone()).unwrap(),
        });
        scene.audio_emitters.push(AudioEmitter {
            object: 1,
            clip: 2,
            ..Default::default()
        });
        copy_scene_audio_streams(&scene, &[&project], &project).unwrap();
        copy_scene_audio_streams(&scene, &[&project], &package).unwrap();
        let bundle = root.join("bundle");
        crate::save_bundle_with_virtual_textures(&bundle, &scene, &[&project]).unwrap();
        let restored = gana_core::scene_io::load_bundle(&bundle).unwrap();
        assert_eq!(restored.audio_clips, scene.audio_clips);
        open_scene_audio_stream(&reference, &[&bundle]).unwrap();
        let mut stream = open_scene_audio_stream(&reference, &[&package]).unwrap();
        let mut samples = [0.; 2];
        stream.read_frames(0, &mut samples).unwrap();
        assert_eq!(samples, [0., 0.5]);
        drop(stream);
        let mut wrong = reference.clone();
        wrong.frames += 1;
        assert!(open_scene_audio_stream(&wrong, &[&package]).is_err());
        let mut changed = std::fs::read(project.join(&reference.path)).unwrap();
        *changed.last_mut().unwrap() ^= 1;
        std::fs::write(project.join(&reference.path), changed).unwrap();
        let mut stale = open_scene_audio_stream(&reference, &[&project]).unwrap();
        assert!(stale
            .read_frames(0, &mut samples)
            .unwrap_err()
            .contains("fingerprint"));
        drop(stale);
        let failed_package = root.join("failed-package");
        std::fs::create_dir(&failed_package).unwrap();
        assert!(copy_scene_audio_streams(&scene, &[&project], &failed_package).is_err());
        assert!(!failed_package.join(&reference.path).exists());
        std::fs::write(package.join(&reference.path), b"conflict").unwrap();
        assert!(copy_scene_audio_streams(&scene, &[&project], &package).is_err());
        assert!(open_scene_audio_stream(&reference, &[&package]).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
