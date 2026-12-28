//! Embedded scene audio records. Samples preserve their exact f32 bits.
use crate::{
    AudioClip, AudioEmitter, AudioStart, Scene, SceneAudioBus, SceneAudioClip, SceneAudioZone,
};
use std::fmt::Write;

pub(crate) fn encode(scene: &Scene, out: &mut String) -> Result<(), String> {
    scene.validate_audio()?;
    for asset in &scene.audio_clips {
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
    if parts.first() == Some(&"audio-clip") {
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
