//! Scene audio playback independent of the editor and output device.
use crate::{AudioBus, AudioMixer, AudioZone, Listener, SpatialSource, VoiceHandle, VoiceSettings};
use gana_core::{AudioEmitter, AudioStart, Scene, SceneAudioBus};
use std::{collections::HashMap, sync::Arc};

/// Opens a validated project audio product on demand. The host owns path resolution.
pub type AudioStreamResolver = Arc<
    dyn Fn(&gana_core::AudioStreamReference) -> Result<Box<dyn gana_core::PcmSource>, String>
        + Send
        + Sync,
>;

struct Emitter {
    config: AudioEmitter,
    position: [f32; 3],
    velocity: [f32; 3],
    voice: Option<VoiceHandle>,
}

/// Plays embedded scene clips into a stereo mixer. The caller supplies an output device.
pub struct SceneAudio {
    mixer: AudioMixer,
    clips: HashMap<u64, gana_core::AudioClip>,
    emitters: Vec<Emitter>,
    zones: Vec<gana_core::SceneAudioZone>,
    resolver: Option<AudioStreamResolver>,
}

impl SceneAudio {
    /// Reconcile a streamed resident scene without restarting unchanged voices.
    /// Newly resident SceneStart emitters start on entry. Eviction stops their voices.
    pub fn sync_resident(&mut self, scene: &Scene) -> Result<(), String> {
        scene.validate_audio()?;
        let transforms = scene.world_transforms()?;
        let positions: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(transforms)
            .map(|(object, transform)| (object.id, transform.translation))
            .collect();
        let clips: HashMap<_, _> = scene
            .audio_clips
            .iter()
            .map(|clip| (clip.id, clip.clip.clone()))
            .collect();
        let unchanged_clips: std::collections::HashSet<_> = clips
            .iter()
            .filter(|(id, clip)| self.clips.get(id) == Some(*clip))
            .map(|(id, _)| *id)
            .collect();
        let zones = scene
            .audio_zones
            .iter()
            .map(|z| AudioZone {
                center: positions[&z.object],
                inner_radius: z.inner_radius,
                outer_radius: z.outer_radius,
                wet: z.wet,
                feedback: z.feedback,
            })
            .collect();
        self.mixer
            .ensure_voice_capacity(scene.audio_emitters.len().max(1))?;
        // Validate zones before changing voices or ownership.
        self.mixer.set_zones(zones)?;
        let configs: HashMap<_, _> = scene.audio_emitters.iter().map(|e| (e.object, e)).collect();
        let mut retained = HashMap::new();
        for emitter in self.emitters.drain(..) {
            let unchanged = configs.get(&emitter.config.object).is_some_and(|config| {
                **config == emitter.config && unchanged_clips.contains(&config.clip)
            });
            if unchanged {
                retained.insert(emitter.config.object, emitter);
            } else if let Some(voice) = emitter.voice {
                self.mixer.stop(voice);
            }
        }
        self.clips = clips;
        self.zones = scene.audio_zones.clone();
        let mut start = Vec::new();
        for config in &scene.audio_emitters {
            let position = positions[&config.object];
            let emitter = if let Some(mut emitter) = retained.remove(&config.object) {
                emitter.position = position;
                emitter.velocity = [0.; 3];
                if let Some(voice) = emitter.voice {
                    if self.mixer.update(voice, Self::settings(&emitter)).is_err() {
                        emitter.voice = None;
                    }
                }
                emitter
            } else {
                if config.start == AudioStart::SceneStart {
                    start.push(self.emitters.len());
                }
                Emitter {
                    config: config.clone(),
                    position,
                    velocity: [0.; 3],
                    voice: None,
                }
            };
            self.emitters.push(emitter);
        }
        for index in start {
            self.start(index)?;
        }
        Ok(())
    }

    /// The voice pool grows as emitters become resident, outside rendering.
    pub fn new_streamed(scene: &Scene, rate: u32) -> Result<Self, String> {
        Self::new_with_resolver(scene, rate, None)
    }

    pub fn new_with_resolver(
        scene: &Scene,
        rate: u32,
        resolver: Option<AudioStreamResolver>,
    ) -> Result<Self, String> {
        let mut audio = Self {
            mixer: AudioMixer::new(rate, scene.audio_emitters.len().max(1))?,
            clips: HashMap::new(),
            emitters: Vec::new(),
            zones: Vec::new(),
            resolver,
        };
        audio.sync_resident(scene)?;
        Ok(audio)
    }

    /// Replace the resident scene while retaining the host's asset resolver.
    pub fn reset_scene(&mut self, scene: &Scene) -> Result<(), String> {
        *self = Self::new_with_resolver(scene, self.mixer.sample_rate(), self.resolver.clone())?;
        Ok(())
    }

    pub(crate) fn validate_origin_shift(&self, delta: [f32; 3]) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid audio origin shift".into());
        }
        for emitter in &self.emitters {
            crate::spatial_origin::shifted_bounded_position(emitter.position, delta)?;
        }
        self.mixer.validate_origin_shift(delta)
    }

    /// Shift playback and emitter history together. Shift the scene and future
    /// listener samples into the same frame before the next update.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        self.validate_origin_shift(delta)?;
        self.mixer.shift_origin(delta)?;
        for emitter in &mut self.emitters {
            emitter.position = std::array::from_fn(|i| emitter.position[i] - delta[i]);
        }
        Ok(())
    }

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
                    velocity: [0.; 3],
                    voice: None,
                })
                .collect(),
            zones: scene.audio_zones.clone(),
            resolver: None,
        };
        audio.mixer.set_zones(
            audio
                .zones
                .iter()
                .map(|z| AudioZone {
                    center: positions[&z.object],
                    inner_radius: z.inner_radius,
                    outer_radius: z.outer_radius,
                    wet: z.wet,
                    feedback: z.feedback,
                })
                .collect(),
        )?;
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
                velocity: emitter.velocity,
                min_distance: config.min_distance,
                max_distance: config.max_distance,
            }),
        }
    }

    fn start(&mut self, index: usize) -> Result<(), String> {
        let emitter = &mut self.emitters[index];
        let clip = self
            .clips
            .get(&emitter.config.clip)
            .ok_or("Missing audio clip")?
            .clone();
        let stream = if let Some(reference) = clip.stream_reference() {
            let resolver = self
                .resolver
                .as_ref()
                .ok_or("No audio stream resolver configured")?;
            let source = resolver(reference)?;
            if source.sample_rate() != reference.sample_rate
                || source.channels() != usize::from(reference.channels)
                || source.frames() != reference.frames
            {
                return Err("Resolved audio stream metadata changed".into());
            }
            Some(crate::AudioStream::new_suspended(source, 4096, 4)?)
        } else {
            None
        };
        if let Some(handle) = emitter.voice.take() {
            self.mixer.stop(handle);
        }
        emitter.voice = Some(if let Some(stream) = stream {
            self.mixer
                .play_suspended_stream(stream, Self::settings(emitter))?
        } else {
            self.mixer.play(clip, Self::settings(emitter))?
        });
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
        self.update_positions_inner(scene, None)
    }

    /// Refresh positions and derive velocity for spatial Doppler. Teleports above 1000 units/s reset velocity.
    pub fn update_positions_timed(&mut self, scene: &Scene, seconds: f32) -> Result<(), String> {
        if !seconds.is_finite() || seconds <= 0. {
            return Err("Invalid audio update time".into());
        }
        self.update_positions_inner(scene, Some(seconds))
    }

    fn update_positions_inner(
        &mut self,
        scene: &Scene,
        seconds: Option<f32>,
    ) -> Result<(), String> {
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
        let zones = self
            .zones
            .iter()
            .map(|z| {
                Ok(AudioZone {
                    center: *positions
                        .get(&z.object)
                        .ok_or("Missing audio zone object")?,
                    inner_radius: z.inner_radius,
                    outer_radius: z.outer_radius,
                    wet: z.wet,
                    feedback: z.feedback,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.mixer.set_zones(zones)?;
        for emitter in &mut self.emitters {
            let position = positions[&emitter.config.object];
            let velocity = seconds.map_or([0.; 3], |dt| {
                std::array::from_fn(|i| (position[i] - emitter.position[i]) / dt)
            });
            let speed = velocity[0].hypot(velocity[1]).hypot(velocity[2]);
            emitter.velocity = if speed.is_finite() && speed <= 1000. {
                velocity
            } else {
                [0.; 3]
            };
            emitter.position = position;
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

    struct ConstantSource;
    impl gana_core::PcmSource for ConstantSource {
        fn sample_rate(&self) -> u32 {
            8_000
        }
        fn channels(&self) -> usize {
            1
        }
        fn frames(&self) -> u64 {
            80_000
        }
        fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
            let count = output.len().min((80_000 - frame) as usize);
            output[..count].fill(0.25);
            Ok(count)
        }
    }

    #[test]
    fn streamed_scene_starts_interacts_and_keeps_resolver_after_reset() {
        let mut scene = scene();
        scene.audio_clips[0].clip = AudioClip::from_stream(gana_core::AudioStreamReference {
            path: "audio/test.wav".into(),
            sample_rate: 8_000,
            channels: 1,
            frames: 80_000,
            fingerprint: None,
        })
        .unwrap();
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        assert!(SceneAudio::new_with_resolver(&scene, 48_000, None).is_err());
        let opens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&opens);
        let resolver: AudioStreamResolver = Arc::new(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(Box::new(ConstantSource))
        });
        let mut audio = SceneAudio::new_with_resolver(&scene, 48_000, Some(resolver)).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut output = [0.; 128];
        loop {
            audio.render(&mut output).unwrap();
            if output.iter().any(|v| *v > 0.) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "stream did not refill"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        scene.audio_emitters[0].start = AudioStart::Interact;
        audio.reset_scene(&scene).unwrap();
        assert!(audio.interact(1).unwrap());
        assert_eq!(opens.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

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
    fn audio_rebase_preserves_playback_zones_and_velocity() {
        let mut scene = scene();
        scene.objects[0].transform.position = [5004., 0., 0.];
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        scene.audio_emitters[0].spatial = true;
        scene.audio_emitters[0].looping = true;
        scene.audio_zones.push(gana_core::SceneAudioZone {
            object: 1,
            inner_radius: 1.,
            outer_radius: 20.,
            wet: 0.8,
            feedback: 0.3,
        });
        let mut reference = SceneAudio::new(&scene, 8_000).unwrap();
        let mut shifted = SceneAudio::new(&scene, 8_000).unwrap();
        let listener = Listener {
            position: [5000., 0., 0.],
            ..Default::default()
        };
        reference.set_listener(listener).unwrap();
        shifted.set_listener(listener).unwrap();
        let (mut a, mut b) = ([0.; 64], [0.; 64]);
        reference.render(&mut a).unwrap();
        shifted.render(&mut b).unwrap();
        assert_eq!(a, b);
        assert!(shifted.shift_origin([1e10, 0., 0.]).is_err());
        shifted.shift_origin([5120., 0., 0.]).unwrap();
        reference.render(&mut a).unwrap();
        shifted.render(&mut b).unwrap();
        assert_eq!(a, b);
        scene.objects[0].transform.position[0] += 1.;
        reference.update_positions_timed(&scene, 0.5).unwrap();
        scene.objects[0].transform.position[0] -= 5120.;
        shifted.update_positions_timed(&scene, 0.5).unwrap();
        assert_eq!(reference.emitters[0].velocity, shifted.emitters[0].velocity);
        shifted
            .set_listener(Listener {
                position: [-120., 0., 0.],
                ..listener
            })
            .unwrap();
        reference.render(&mut a).unwrap();
        shifted.render(&mut b).unwrap();
        assert_eq!(a, b);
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
    fn streamed_residency_keeps_voice_cursor_and_stops_evicted_emitters() {
        let mut scene = scene();
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        scene.audio_emitters[0].looping = true;
        scene.audio_clips[0].clip =
            AudioClip::new(8_000, 1, (0..64).map(|i| i as f32 / 64.).collect()).unwrap();
        let mut reference = SceneAudio::new(&scene, 8_000).unwrap();
        let mut streamed = SceneAudio::new_streamed(&scene, 8_000).unwrap();
        let (mut a, mut b) = ([0.; 8], [0.; 8]);
        reference.render(&mut a).unwrap();
        streamed.render(&mut b).unwrap();
        assert_eq!(a, b);
        streamed.sync_resident(&scene).unwrap();
        reference.render(&mut a).unwrap();
        streamed.render(&mut b).unwrap();
        assert_eq!(a, b);
        let mut invalid = scene.clone();
        invalid.audio_clips.clear();
        assert!(streamed.sync_resident(&invalid).is_err());
        reference.render(&mut a).unwrap();
        streamed.render(&mut b).unwrap();
        assert_eq!(a, b);
        streamed.sync_resident(&Scene::default()).unwrap();
        streamed.render(&mut b).unwrap();
        assert_eq!(b, [0.; 8]);
        streamed.sync_resident(&scene).unwrap();
        streamed.render(&mut b).unwrap();
        let mut fresh = SceneAudio::new(&scene, 8_000).unwrap();
        fresh.render(&mut a).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn streamed_interactions_and_zones_follow_residency() {
        let mut scene = scene();
        scene.audio_zones.push(gana_core::SceneAudioZone {
            object: 1,
            inner_radius: 1.,
            outer_radius: 10.,
            wet: 0.5,
            feedback: 0.2,
        });
        let mut audio = SceneAudio::new_streamed(&Scene::default(), 8_000).unwrap();
        assert!(!audio.interact(1).unwrap());
        audio.sync_resident(&scene).unwrap();
        assert!(audio.interact(1).unwrap());
        assert_eq!(audio.zones.len(), 1);
        audio.sync_resident(&Scene::default()).unwrap();
        assert!(!audio.interact(1).unwrap());
        assert!(audio.zones.is_empty());
    }

    #[test]
    fn streamed_voice_pool_grows_without_restarting_existing_voice() {
        let mut scene = scene();
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        let mut audio = SceneAudio::new_streamed(&scene, 8_000).unwrap();
        let voice = audio.emitters[0].voice;
        for id in 2..=1025 {
            scene.objects.push(gana_core::SceneObject {
                id,
                ..scene.objects[0].clone()
            });
            scene.audio_emitters.push(AudioEmitter {
                object: id,
                clip: scene.audio_emitters[0].clip,
                start: AudioStart::Interact,
                ..Default::default()
            });
        }
        audio.sync_resident(&scene).unwrap();
        assert_eq!(audio.mixer.voice_capacity(), 1025);
        assert_eq!(audio.emitters[0].voice, voice);
        assert!(audio.interact(1025).unwrap());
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

    #[test]
    fn timed_updates_supply_velocity_and_reset_teleports() {
        let mut scene = scene();
        let mut audio = SceneAudio::new(&scene, 8_000).unwrap();
        scene.objects[0].transform.position[0] = 2.;
        audio.update_positions_timed(&scene, 0.5).unwrap();
        assert_eq!(audio.emitters[0].velocity, [4., 0., 0.]);
        assert!(audio.update_positions_timed(&scene, 0.).is_err());
        scene.objects[0].transform.position[0] = 2000.;
        audio.update_positions_timed(&scene, 0.5).unwrap();
        assert_eq!(audio.emitters[0].velocity, [0.; 3]);
    }

    #[test]
    fn scene_zones_follow_object_transforms() {
        let mut scene = scene();
        scene.audio_emitters[0].start = AudioStart::SceneStart;
        scene.audio_zones.push(gana_core::SceneAudioZone {
            object: 1,
            inner_radius: 1.,
            outer_radius: 2.,
            wet: 1.,
            feedback: 0.,
        });
        let mut audio = SceneAudio::new(&scene, 8_000).unwrap();
        let mut output = vec![0.; 1200];
        audio.render(&mut output).unwrap();
        let delay = (8_000_f32 * 0.071) as usize * 2;
        assert!(output[delay] > 0.);
        scene.objects[0].transform.position[0] = 20.;
        audio.update_positions(&scene).unwrap();
        scene.objects.clear();
        assert!(audio.update_positions(&scene).is_err());
    }
}
