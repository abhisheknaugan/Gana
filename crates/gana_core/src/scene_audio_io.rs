//! Embedded scene audio records. Samples preserve their exact f32 bits.
use crate::{
    AudioClip, AudioEmitter, AudioStart, Scene, SceneAudioBus, SceneAudioClip, SceneAudioZone,
};
use std::fmt::Write;

pub(crate) fn encode(scene: &Scene, out: &mut String) -> Result<(), String> {
    scene.validate_audio()?;
    for asset in &scene.audio_clips {
        if let Some(stream) = asset.clip.stream_reference() {
            write!(
                out,
                "audio-stream {} {} {} {} ",
                asset.id, stream.sample_rate, stream.channels, stream.frames
            )
            .map_err(|e| e.to_string())?;
            for byte in stream.path.as_bytes() {
                write!(out, "{byte:02x}").map_err(|e| e.to_string())?;
            }
            if let Some(fingerprint) = stream.fingerprint {
                out.push(' ');
                for byte in fingerprint {
                    write!(out, "{byte:02x}").map_err(|e| e.to_string())?;
                }
            }
            out.push('\n');
            continue;
        }
        write!(
            out,
            "audio-clip {} {} {} ",
            asset.id,
            asset.clip.sample_rate(),
            asset.clip.channels()
        )
        .map_err(|e| e.to_string())?;
        for sample in asset.clip.samples() {
            write!(out, "{:08x}", sample.to_bits()).map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    for emitter in &scene.audio_emitters {
        let bus = match emitter.bus {
            SceneAudioBus::Effects => "effects",
            SceneAudioBus::Music => "music",
            SceneAudioBus::Voice => "voice",
        };
        let start = match emitter.start {
            AudioStart::SceneStart => "start",
            AudioStart::Interact => "interact",
        };
        writeln!(
            out,
            "audio-emitter {} {} {bus} {start} {} {} {} {} {} {}",
            emitter.object,
            emitter.clip,
            emitter.gain,
            emitter.pitch,
            u8::from(emitter.looping),
            u8::from(emitter.spatial),
            emitter.min_distance,
            emitter.max_distance
        )
        .map_err(|e| e.to_string())?;
    }
    for zone in &scene.audio_zones {
        writeln!(
            out,
            "audio-zone {} {} {} {} {}",
            zone.object, zone.inner_radius, zone.outer_radius, zone.wet, zone.feedback
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn decode_line(line: &str, scene: &mut Scene) -> Result<(), String> {
    let parts: Vec<_> = line.split_whitespace().collect();
    if parts.first() == Some(&"audio-stream") {
        if !(6..=7).contains(&parts.len())
            || !parts[5].is_ascii()
            || parts[5].len() % 2 != 0
            || parts[5].len() > 8192
        {
            return Err("Invalid audio stream record".into());
        }
        let bytes = parts[5]
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let digits = std::str::from_utf8(pair).map_err(|_| "Invalid audio stream path")?;
                u8::from_str_radix(digits, 16).map_err(|_| "Invalid audio stream path")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let reference = crate::AudioStreamReference {
            path: String::from_utf8(bytes).map_err(|_| "Invalid audio stream path")?,
            sample_rate: parts[2].parse().map_err(|_| "Invalid audio stream rate")?,
            channels: parts[3]
                .parse()
                .map_err(|_| "Invalid audio stream channels")?,
            frames: parts[4]
                .parse()
                .map_err(|_| "Invalid audio stream frames")?,
            fingerprint: parts
                .get(6)
                .map(|hex| {
                    if hex.len() != 64 || !hex.is_ascii() {
                        return Err("Invalid audio stream fingerprint");
                    }
                    let mut digest = [0; 32];
                    for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
                        *byte = u8::from_str_radix(
                            std::str::from_utf8(pair)
                                .map_err(|_| "Invalid audio stream fingerprint")?,
                            16,
                        )
                        .map_err(|_| "Invalid audio stream fingerprint")?;
                    }
                    Ok(digest)
                })
                .transpose()?,
        };
        scene.audio_clips.push(SceneAudioClip {
            id: parts[1].parse().map_err(|_| "Invalid audio clip ID")?,
            clip: AudioClip::from_stream(reference)?,
        });
    } else if parts.first() == Some(&"audio-clip") {
        if parts.len() != 5 {
            return Err("Invalid audio clip record".into());
        }
        let id = parts[1].parse().map_err(|_| "Invalid audio clip ID")?;
        let rate = parts[2].parse().map_err(|_| "Invalid audio rate")?;
        let channels = parts[3].parse().map_err(|_| "Invalid audio channels")?;
        let hex = parts[4];
        if !hex.is_ascii() || hex.len() % 8 != 0 {
            return Err("Invalid audio samples".into());
        }
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(hex.len() / 8)
            .map_err(|_| "Insufficient memory for audio samples")?;
        for chunk in hex.as_bytes().as_chunks::<8>().0 {
            let digits = std::str::from_utf8(chunk).map_err(|_| "Invalid audio sample")?;
            let bits = u32::from_str_radix(digits, 16).map_err(|_| "Invalid audio sample")?;
            samples.push(f32::from_bits(bits));
        }
        scene.audio_clips.push(SceneAudioClip {
            id,
            clip: AudioClip::new(rate, channels, samples)?,
        });
    } else if parts.first() == Some(&"audio-emitter") {
        if parts.len() != 11 {
            return Err("Invalid audio emitter record".into());
        }
        let flag = |s| match s {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err("Invalid audio flag"),
        };
        let number = |s: &str| s.parse::<f32>().map_err(|_| "Invalid audio number");
        let emitter = AudioEmitter {
            object: parts[1].parse().map_err(|_| "Invalid audio object")?,
            clip: parts[2].parse().map_err(|_| "Invalid audio clip ID")?,
            bus: match parts[3] {
                "effects" => SceneAudioBus::Effects,
                "music" => SceneAudioBus::Music,
                "voice" => SceneAudioBus::Voice,
                _ => return Err("Invalid audio bus".into()),
            },
            start: match parts[4] {
                "start" => AudioStart::SceneStart,
                "interact" => AudioStart::Interact,
                _ => return Err("Invalid audio start".into()),
            },
            gain: number(parts[5])?,
            pitch: number(parts[6])?,
            looping: flag(parts[7])?,
            spatial: flag(parts[8])?,
            min_distance: number(parts[9])?,
            max_distance: number(parts[10])?,
        };
        emitter.validate()?;
        scene.audio_emitters.push(emitter);
    } else if parts.first() == Some(&"audio-zone") {
        if parts.len() != 6 {
            return Err("Invalid audio zone record".into());
        }
        let number = |s: &str| s.parse::<f32>().map_err(|_| "Invalid audio zone number");
        let zone = SceneAudioZone {
            object: parts[1].parse().map_err(|_| "Invalid audio zone object")?,
            inner_radius: number(parts[2])?,
            outer_radius: number(parts[3])?,
            wet: number(parts[4])?,
            feedback: number(parts[5])?,
        };
        zone.validate()?;
        scene.audio_zones.push(zone);
    } else {
        return Err("Invalid audio record".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene_io, SceneObject, Transform};

    fn scene() -> Scene {
        Scene {
            objects: vec![SceneObject {
                id: 1,
                parent: None,
                mesh: None,
                material: None,
                name: "Speaker".into(),
                transform: Transform::default(),
            }],
            audio_clips: vec![SceneAudioClip {
                id: 7,
                clip: AudioClip::new(8_000, 1, vec![0., -0.5, 1.]).unwrap(),
            }],
            audio_emitters: vec![AudioEmitter {
                object: 1,
                clip: 7,
                start: AudioStart::Interact,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn audio_round_trips_and_legacy_defaults_empty() {
        let scene = scene();
        let text = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
        assert!(
            scene_io::decode("gana-scene 25\nlighting 0 1 0 1 0.2 1 medium 0\n")
                .unwrap()
                .audio_emitters
                .is_empty()
        );
    }

    #[test]
    fn streamed_references_round_trip_and_reject_unsafe_paths() {
        let reference = crate::AudioStreamReference {
            path: "audio/forest ambience.wav".into(),
            sample_rate: 48_000,
            channels: 2,
            frames: 5_000_000_000,
            fingerprint: None,
        };
        let mut scene = scene();
        scene.audio_clips[0].clip = AudioClip::from_stream(reference.clone()).unwrap();
        let text = scene_io::encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 69\n"));
        assert!(text.len() < 4096);
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
        let split = crate::WorldSceneCells::split(&scene, 32.).unwrap();
        let joined = crate::WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(joined.audio_clips, scene.audio_clips);
        for path in ["audio/forest.ogg", "audio/forest.OGA"] {
            let mut compressed = scene.clone();
            compressed.audio_clips[0].clip = AudioClip::from_stream(crate::AudioStreamReference {
                path: path.into(),
                ..reference.clone()
            })
            .unwrap();
            assert_eq!(
                scene_io::decode(&scene_io::encode(&compressed).unwrap()).unwrap(),
                compressed
            );
        }
        for path in [
            "../outside.wav",
            "/root.wav",
            "C:/file.wav",
            "audio\\file.wav",
            "audio//file.wav",
            "audio/file.mp3",
        ] {
            assert!(AudioClip::from_stream(crate::AudioStreamReference {
                path: path.into(),
                ..reference.clone()
            })
            .is_err());
        }
        assert!(scene_io::decode(&text.replacen("gana-scene 69", "gana-scene 68", 1)).is_err());
    }

    #[test]
    fn fingerprinted_streams_round_trip_and_reject_invalid_records() {
        let mut scene = scene();
        scene.audio_clips[0].clip = AudioClip::from_stream(crate::AudioStreamReference {
            path: "audio/forest.ogg".into(),
            sample_rate: 48_000,
            channels: 2,
            frames: 100_000,
            fingerprint: Some([0xab; 32]),
        })
        .unwrap();
        let text = scene_io::encode(&scene).unwrap();
        assert!(text.starts_with("gana-scene 70\n"));
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
        assert!(scene_io::decode(&text.replacen("gana-scene 70", "gana-scene 69", 1)).is_err());
        let hash = "ab".repeat(32);
        assert!(scene_io::decode(&text.replacen(&hash, "zz", 1)).is_err());
        assert!(scene_io::decode(&text.replacen(&hash, &"zz".repeat(32), 1)).is_err());
    }

    #[test]
    fn large_audio_scene_round_trips_past_legacy_limits() {
        let mut scene = scene();
        scene.audio_clips[0].clip = AudioClip::new(8_000, 1, vec![0.; 2_000_001]).unwrap();
        for id in 2..=1025 {
            scene.objects.push(SceneObject {
                id,
                ..scene.objects[0].clone()
            });
            scene.audio_emitters.push(AudioEmitter {
                object: id,
                clip: 7,
                ..Default::default()
            });
        }
        for object in 1..=129 {
            scene.audio_zones.push(SceneAudioZone {
                object,
                inner_radius: 1.,
                outer_radius: 2.,
                wet: 0.5,
                feedback: 0.2,
            });
        }
        let text = scene_io::encode(&scene).unwrap();
        assert_eq!(scene_io::decode(&text).unwrap(), scene);
    }

    #[test]
    fn zones_round_trip_and_follow_world_cells() {
        let mut scene = scene();
        scene.audio_zones.push(SceneAudioZone {
            object: 1,
            inner_radius: 2.,
            outer_radius: 10.,
            wet: 0.6,
            feedback: 0.35,
        });
        let encoded = scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 53"));
        assert_eq!(scene_io::decode(&encoded).unwrap(), scene);
        let split = crate::WorldSceneCells::split(&scene, 32.).unwrap();
        let combined =
            crate::WorldSceneCells::combine(&split.global, split.cells.values()).unwrap();
        assert_eq!(combined.audio_zones, scene.audio_zones);
        scene.audio_zones[0].outer_radius = f32::NAN;
        assert!(scene.validate_audio().is_err());
        scene.audio_zones[0].outer_radius = 10.;
        scene.audio_zones[0].object = 99;
        assert!(scene.validate_audio().is_err());
    }

    #[test]
    fn rejects_invalid_samples_and_references() {
        let mut scene = scene();
        scene.audio_emitters[0].clip = 9;
        assert!(scene_io::encode(&scene).is_err());
        scene.audio_emitters[0].clip = 7;
        scene.audio_emitters.push(scene.audio_emitters[0].clone());
        assert!(scene.validate_audio().is_err());
        let text = scene_io::encode(&self::scene()).unwrap();
        assert!(scene_io::decode(&text.replace("00000000bf000000", "7fc00000bf000000")).is_err());
    }
}
