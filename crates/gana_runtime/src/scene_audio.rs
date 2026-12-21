//! Scene audio playback independent of the editor and output device.
use crate::{AudioBus, AudioMixer, Listener, SpatialSource, VoiceHandle, VoiceSettings};
use gana_core::{AudioEmitter, AudioStart, Scene, SceneAudioBus};
use std::collections::HashMap;

struct Emitter {
    config: AudioEmitter,
    position: [f32; 3],
    voice: Option<VoiceHandle>,
}

/// Plays embedded scene clips into a stereo mixer. The caller supplies an output device.
pub struct SceneAudio {
    mixer: AudioMixer,
    clips: HashMap<u64, gana_core::AudioClip>,
    emitters: Vec<Emitter>,
}

impl SceneAudio {
    pub fn new(scene: &Scene, rate: u32) -> Result<Self, String> {
        scene.validate_audio()?;
        let transforms = scene.world_transforms()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(transforms)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        let mut audio = Self {
            mixer: AudioMixer::new(rate, scene.audio_emitters.len().max(1))?,
            clips: scene
                .audio_clips
                .iter()
                .map(|c| (c.id, c.clip.clone()))
                .collect(),
            emitters: scene
                .audio_emitters
                .iter()
                .map(|config| Emitter {
                    config: config.clone(),
                    position: positions[&config.object],
                    voice: None,
                })
                .collect(),
        };
        for i in 0..audio.emitters.len() {
            if audio.emitters[i].config.start == AudioStart::SceneStart {
                audio.start(i)?;
            }
        }
        Ok(audio)
    }

    fn settings(emitter: &Emitter) -> VoiceSettings {
        let config = &emitter.config;
        VoiceSettings {
            bus: match config.bus {
                SceneAudioBus::Effects => AudioBus::Effects,
                SceneAudioBus::Music => AudioBus::Music,
                SceneAudioBus::Voice => AudioBus::Voice,
            },
            gain: config.gain,
            pitch: config.pitch,
            looping: config.looping,
            spatial: config.spatial.then_some(SpatialSource {
                position: emitter.position,
                velocity: [0.; 3],
                min_distance: config.min_distance,
                max_distance: config.max_distance,
            }),
        }
    }

    fn start(&mut self, index: usize) -> Result<(), String> {
        let emitter = &mut self.emitters[index];
        if let Some(handle) = emitter.voice.take() {
            self.mixer.stop(handle);
        }
        let clip = self
            .clips
            .get(&emitter.config.clip)
            .ok_or("Missing audio clip")?
            .clone();
        emitter.voice = Some(self.mixer.play(clip, Self::settings(emitter))?);
        Ok(())
    }

    /// Restart the object's interaction clip, if it has one.
    pub fn interact(&mut self, object: u64) -> Result<bool, String> {
        let Some(index) = self
            .emitters
            .iter()
            .position(|e| e.config.object == object && e.config.start == AudioStart::Interact)
        else {
            return Ok(false);
        };
        self.start(index)?;
        Ok(true)
    }

    pub fn set_listener(&mut self, listener: Listener) -> Result<(), String> {
        self.mixer.set_listener(listener)
    }

    /// Refresh positions for moving objects. The scene must retain all emitter objects.
    pub fn update_positions(&mut self, scene: &Scene) -> Result<(), String> {
        let transforms = scene.world_transforms()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(transforms)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        if self
            .emitters
            .iter()
            .any(|e| !positions.contains_key(&e.config.object))
        {
            return Err("Missing audio emitter object".into());
        }
        for emitter in &mut self.emitters {
            emitter.position = positions[&emitter.config.object];
            if let Some(handle) = emitter.voice {
                if self.mixer.update(handle, Self::settings(emitter)).is_err() {
                    emitter.voice = None;
                }
            }
        }
        Ok(())
    }

    pub fn render(&mut self, output: &mut [f32]) -> Result<(), String> {
        self.mixer.render(output)
    }

    pub fn mixer(&mut self) -> &mut AudioMixer {
        &mut self.mixer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{AudioClip, SceneAudioClip, SceneObject, Transform};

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
                id: 2,
                clip: AudioClip::new(8_000, 1, vec![1.; 8]).unwrap(),
            }],
            audio_emitters: vec![AudioEmitter {
                object: 1,
                clip: 2,
                start: AudioStart::Interact,
                spatial: false,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn interaction_starts_and_restarts_a_clip() {
        let mut audio = SceneAudio::new(&scene(), 8_000).unwrap();
        let mut out = [0.; 4];
        audio.render(&mut out).unwrap();
        assert_eq!(out, [0.; 4]);
        assert!(!audio.interact(9).unwrap());
        assert!(audio.interact(1).unwrap());
        audio.render(&mut out).unwrap();
        assert!(out[0] > 0.);
        assert!(audio.interact(1).unwrap());
        audio.render(&mut out).unwrap();
        assert!(out[0] > 0.);
    }

    #[test]
    fn start_and_position_updates_validate_objects() {
        let mut scene = scene();
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        let mut audio = SceneAudio::new(&scene, 8_000).unwrap();
        let mut out = [0.; 4];
        audio.render(&mut out).unwrap();
        assert!(out[0] > 0.);
        assert!(!audio.interact(1).unwrap());
        scene.objects.clear();
        assert!(audio.update_positions(&scene).is_err());
    }
}
