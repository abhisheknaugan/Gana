use gana_core::AudioClip;

type V = [f32; 3];
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn length(v: V) -> f32 {
    dot(v, v).sqrt()
}
fn finite(v: V) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= 1e9)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioBus {
    Effects,
    Music,
    Voice,
}
impl AudioBus {
    fn index(self) -> usize {
        match self {
            Self::Effects => 0,
            Self::Music => 1,
            Self::Voice => 2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub position: V,
    pub velocity: V,
    pub right: V,
}
impl Default for Listener {
    fn default() -> Self {
        Self {
            position: [0.; 3],
            velocity: [0.; 3],
            right: [1., 0., 0.],
        }
    }
}

/// Derive listener velocity from successive world positions for spatial audio.
#[derive(Default, Debug)]
pub struct ListenerMotion {
    previous: Option<V>,
}

impl ListenerMotion {
    pub(crate) fn validate_origin_shift(&self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid audio origin shift".into());
        }
        self.previous
            .map(|p| crate::spatial_origin::shifted_bounded_position(p, delta))
            .transpose()?;
        Ok(())
    }

    /// Shift the previous sample so rebasing does not create a false velocity.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        self.validate_origin_shift(delta)?;
        self.previous = self
            .previous
            .map(|p| crate::spatial_origin::shifted_bounded_position(p, delta))
            .transpose()?;
        Ok(())
    }

    /// Reset after a pause, camera cut or scene change.
    pub fn reset(&mut self) {
        self.previous = None;
    }

    /// Invalid intervals and teleports produce zero velocity.
    pub fn sample(&mut self, position: V, seconds: f32) -> V {
        if !finite(position) {
            self.reset();
            return [0.; 3];
        }
        let previous = self.previous.replace(position);
        let Some(previous) = previous else {
            return [0.; 3];
        };
        if !seconds.is_finite() || seconds <= 0. || seconds > 0.25 {
            return [0.; 3];
        }
        let velocity = sub(position, previous).map(|v| v / seconds);
        let speed = velocity[0].hypot(velocity[1]).hypot(velocity[2]);
        if speed.is_finite() && speed <= 1000. {
            velocity
        } else {
            [0.; 3]
        }
    }
}

fn doppler_ratio(radial: f32) -> f32 {
    343. / (343. + radial.clamp(-171.5, 343.))
}

#[derive(Clone, Copy, Debug)]
pub struct SpatialSource {
    pub position: V,
    pub velocity: V,
    pub min_distance: f32,
    pub max_distance: f32,
}
impl SpatialSource {
    fn validate(self) -> bool {
        finite(self.position)
            && finite(self.velocity)
            && self.min_distance.is_finite()
            && self.max_distance.is_finite()
            && self.min_distance > 0.
            && self.max_distance > self.min_distance
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VoiceSettings {
    pub bus: AudioBus,
    pub gain: f32,
    pub pitch: f32,
    pub looping: bool,
    pub spatial: Option<SpatialSource>,
}
impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            bus: AudioBus::Effects,
            gain: 1.,
            pitch: 1.,
            looping: false,
            spatial: None,
        }
    }
}
impl VoiceSettings {
    fn validate(self) -> bool {
        self.gain.is_finite()
            && (0. ..=4.).contains(&self.gain)
            && self.pitch.is_finite()
            && (0.125..=8.).contains(&self.pitch)
            && self.spatial.is_none_or(SpatialSource::validate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceHandle {
    slot: usize,
    generation: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioZone {
    pub center: [f32; 3],
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub wet: f32,
    pub feedback: f32,
}
struct Voice {
    source: VoiceSource,
    settings: VoiceSettings,
    cursor: f64,
    gain: f32,
    ramp_remaining: u32,
    virtualized: bool,
}
enum VoiceSource {
    Clip(AudioClip),
    Stream(crate::AudioStream),
}

impl VoiceSource {
    fn metadata(&self) -> (u32, usize, u64) {
        match self {
            Self::Clip(clip) => (clip.sample_rate(), clip.channels(), clip.frames() as u64),
            Self::Stream(stream) => stream.metadata(),
        }
    }
}
struct Slot {
    generation: u32,
    voice: Option<Voice>,
}

/// A bounded stereo PCM mixer. Rendering does not allocate.
pub struct AudioMixer {
    rate: u32,
    slots: Vec<Slot>,
    listener: Listener,
    master: f32,
    buses: [f32; 3],
    delay: Vec<[f32; 2]>,
    delay_cursor: usize,
    wet: f32,
    feedback: f32,
    zones: Vec<AudioZone>,
    gain_ramp_frames: u32,
    reverb_current: [f32; 2],
    reverb_target: [f32; 2],
    reverb_ramp_frames: u32,
    reverb_remaining: u32,
}

impl AudioMixer {
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    /// Maximum simultaneous voices allocated by this mixer.
    pub fn voice_capacity(&self) -> usize {
        self.slots.len()
    }

    /// Grow the voice pool outside the real-time render callback.
    pub fn ensure_voice_capacity(&mut self, capacity: usize) -> Result<(), String> {
        if capacity > self.slots.len() {
            self.slots
                .try_reserve(capacity - self.slots.len())
                .map_err(|_| "Insufficient memory for audio voices")?;
            self.slots.resize_with(capacity, || Slot {
                generation: 0,
                voice: None,
            });
        }
        Ok(())
    }

    pub(crate) fn validate_origin_shift(&self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid audio origin shift".into());
        }
        let shift = |p| crate::spatial_origin::shifted_bounded_position(p, delta);
        shift(self.listener.position)?;
        for zone in &self.zones {
            shift(zone.center)?;
        }
        for voice in self.slots.iter().filter_map(|s| s.voice.as_ref()) {
            if let Some(source) = voice.settings.spatial {
                shift(source.position)?;
            }
        }
        Ok(())
    }

    /// Shift listener, spatial voices and zones without restarting playback or reverb.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        self.validate_origin_shift(delta)?;
        let subtract = |p: V| std::array::from_fn(|i| p[i] - delta[i]);
        self.listener.position = subtract(self.listener.position);
        for zone in &mut self.zones {
            zone.center = subtract(zone.center);
        }
        for voice in self.slots.iter_mut().filter_map(|s| s.voice.as_mut()) {
            if let Some(source) = &mut voice.settings.spatial {
                source.position = subtract(source.position);
            }
        }
        Ok(())
    }

    pub fn new(rate: u32, max_voices: usize) -> Result<Self, String> {
        if !(8_000..=192_000).contains(&rate) || max_voices == 0 {
            return Err("Invalid audio mixer configuration".into());
        }
        let mut mixer = Self {
            rate,
            slots: Vec::new(),
            listener: Listener::default(),
            master: 1.,
            buses: [1.; 3],
            delay: vec![[0.; 2]; (rate as f32 * 0.071) as usize],
            delay_cursor: 0,
            wet: 0.,
            feedback: 0.35,
            zones: Vec::new(),
            gain_ramp_frames: 0,
            reverb_current: [0., 0.35],
            reverb_target: [0., 0.35],
            reverb_ramp_frames: (rate as f32 * 0.02).round() as u32,
            reverb_remaining: 0,
        };
        mixer.ensure_voice_capacity(max_voices)?;
        Ok(mixer)
    }
    pub fn set_listener(&mut self, mut listener: Listener) -> Result<(), String> {
        let n = length(listener.right);
        if !finite(listener.position) || !finite(listener.velocity) || !n.is_finite() || n < 1e-6 {
            return Err("Invalid audio listener".into());
        }
        listener.right = listener.right.map(|v| v / n);
        self.listener = listener;
        Ok(())
    }
    pub fn set_master(&mut self, gain: f32) -> Result<(), String> {
        if !gain.is_finite() || !(0. ..=4.).contains(&gain) {
            return Err("Invalid master gain".into());
        }
        self.master = gain;
        Ok(())
    }

    /// Smooth subsequent voice gain changes over this duration. Zero disables smoothing.
    pub fn set_gain_ramp(&mut self, seconds: f32) -> Result<(), String> {
        if !seconds.is_finite() || !(0. ..=1.).contains(&seconds) {
            return Err("Invalid gain ramp duration".into());
        }
        self.gain_ramp_frames = (seconds * self.rate as f32).round() as u32;
        Ok(())
    }
    pub fn set_bus(&mut self, bus: AudioBus, gain: f32) -> Result<(), String> {
        if !gain.is_finite() || !(0. ..=4.).contains(&gain) {
            return Err("Invalid bus gain".into());
        }
        self.buses[bus.index()] = gain;
        Ok(())
    }
    /// Set the transition duration for reverb and zone changes. Zero applies changes immediately.
    pub fn set_reverb_ramp(&mut self, seconds: f32) -> Result<(), String> {
        if !seconds.is_finite() || !(0. ..=1.).contains(&seconds) {
            return Err("Invalid reverb ramp duration".into());
        }
        self.reverb_ramp_frames = (seconds * self.rate as f32).round() as u32;
        if self.reverb_current != self.reverb_target {
            self.reverb_remaining = self.reverb_ramp_frames;
            if self.reverb_remaining == 0 {
                self.reverb_current = self.reverb_target;
            }
        }
        Ok(())
    }

    pub fn set_reverb(&mut self, wet: f32, feedback: f32) -> Result<(), String> {
        if !wet.is_finite()
            || !feedback.is_finite()
            || !(0. ..=1.).contains(&wet)
            || !(0. ..=0.95).contains(&feedback)
        {
            return Err("Invalid reverb settings".into());
        }
        self.wet = wet;
        self.feedback = feedback;
        Ok(())
    }

    /// The strongest overlapping zone controls the listener's reverb.
    pub fn set_zones(&mut self, zones: Vec<AudioZone>) -> Result<(), String> {
        if zones.iter().any(|z| {
            !finite(z.center)
                || !z.inner_radius.is_finite()
                || !z.outer_radius.is_finite()
                || z.inner_radius < 0.
                || z.outer_radius <= z.inner_radius
                || !z.wet.is_finite()
                || !(0. ..=1.).contains(&z.wet)
                || !z.feedback.is_finite()
                || !(0. ..=0.95).contains(&z.feedback)
        }) {
            return Err("Invalid audio zone".into());
        }
        self.zones = zones;
        Ok(())
    }
    pub fn play(
        &mut self,
        clip: AudioClip,
        settings: VoiceSettings,
    ) -> Result<VoiceHandle, String> {
        if clip.stream_reference().is_some() {
            return Err("Streamed clips require an audio stream resolver".into());
        }
        self.play_source(VoiceSource::Clip(clip), settings)
    }

    /// Play a background-buffered source. Underruns produce silence and hold
    /// the cursor until the requested samples become available.
    pub fn play_stream(
        &mut self,
        stream: crate::AudioStream,
        settings: VoiceSettings,
    ) -> Result<VoiceHandle, String> {
        self.play_source(VoiceSource::Stream(stream), settings)
    }

    pub(crate) fn play_suspended_stream(
        &mut self,
        stream: crate::AudioStream,
        settings: VoiceSettings,
    ) -> Result<VoiceHandle, String> {
        let handle = self.play_source(VoiceSource::Stream(stream), settings)?;
        self.slots[handle.slot]
            .voice
            .as_mut()
            .expect("new voice")
            .virtualized = true;
        Ok(handle)
    }

    fn play_source(
        &mut self,
        source: VoiceSource,
        settings: VoiceSettings,
    ) -> Result<VoiceHandle, String> {
        if !settings.validate() {
            return Err("Invalid voice settings".into());
        }
        let (index, slot) = self
            .slots
            .iter_mut()
            .enumerate()
            .find(|(_, s)| s.voice.is_none())
            .ok_or("Audio voice limit reached")?;
        slot.generation = slot.generation.wrapping_add(1).max(1);
        slot.voice = Some(Voice {
            source,
            settings,
            cursor: 0.,
            gain: settings.gain,
            ramp_remaining: 0,
            virtualized: false,
        });
        Ok(VoiceHandle {
            slot: index,
            generation: slot.generation,
        })
    }

    /// Seek a voice to a source frame. Stream buffers are refilled in the background.
    pub fn seek(&mut self, handle: VoiceHandle, frame: u64) -> Result<(), String> {
        let voice = self
            .slots
            .get_mut(handle.slot)
            .filter(|slot| slot.generation == handle.generation)
            .and_then(|slot| slot.voice.as_mut())
            .ok_or("Invalid audio voice")?;
        if frame >= voice.source.metadata().2 {
            return Err("Invalid audio seek frame".into());
        }
        if let VoiceSource::Stream(stream) = &voice.source {
            stream.seek(frame);
        }
        voice.cursor = frame as f64;
        Ok(())
    }

    /// Inspect a streaming voice without performing source IO.
    pub fn stream_status(&self, handle: VoiceHandle) -> Option<crate::AudioStreamStatus> {
        let voice = self
            .slots
            .get(handle.slot)
            .filter(|s| s.generation == handle.generation)?
            .voice
            .as_ref()?;
        match &voice.source {
            VoiceSource::Stream(stream) => Some(stream.status()),
            VoiceSource::Clip(_) => None,
        }
    }
    pub fn stop(&mut self, handle: VoiceHandle) -> bool {
        let Some(slot) = self.slots.get_mut(handle.slot) else {
            return false;
        };
        if slot.generation != handle.generation {
            return false;
        }
        slot.voice.take().is_some()
    }
    pub fn is_playing(&self, handle: VoiceHandle) -> bool {
        self.slots
            .get(handle.slot)
            .is_some_and(|slot| slot.generation == handle.generation && slot.voice.is_some())
    }
    /// A virtual voice advances its clock without reading or mixing samples.
    pub fn is_virtualized(&self, handle: VoiceHandle) -> bool {
        self.slots
            .get(handle.slot)
            .filter(|slot| slot.generation == handle.generation)
            .and_then(|slot| slot.voice.as_ref())
            .is_some_and(|voice| voice.virtualized)
    }
    pub fn update(&mut self, handle: VoiceHandle, settings: VoiceSettings) -> Result<(), String> {
        if !settings.validate() {
            return Err("Invalid voice settings".into());
        }
        let slot = self
            .slots
            .get_mut(handle.slot)
            .filter(|s| s.generation == handle.generation)
            .ok_or("Stale audio voice")?;
        let voice = slot.voice.as_mut().ok_or("Audio voice has ended")?;
        if voice.settings.gain != settings.gain {
            voice.ramp_remaining = self.gain_ramp_frames;
            if voice.ramp_remaining == 0 {
                voice.gain = settings.gain;
            }
        }
        voice.settings = settings;
        Ok(())
    }
    /// Fill interleaved stereo frames. Sources are linearly resampled.
    pub fn render(&mut self, output: &mut [f32]) -> Result<(), String> {
        if !output.len().is_multiple_of(2) {
            return Err("Stereo output must contain complete frames".into());
        }
        output.fill(0.);
        let listener = self.listener;
        let mut strength = 0.;
        let mut wet = self.wet;
        let mut feedback = self.feedback;
        for zone in &self.zones {
            let distance = length(sub(listener.position, zone.center));
            let t = ((distance - zone.inner_radius) / (zone.outer_radius - zone.inner_radius))
                .clamp(0., 1.);
            let weight = 1. - t * t * (3. - 2. * t);
            if weight > strength {
                strength = weight;
                wet = self.wet * (1. - weight) + zone.wet * weight;
                feedback = self.feedback * (1. - weight) + zone.feedback * weight;
            }
        }
        for slot in &mut self.slots {
            let Some(voice) = &mut slot.voice else {
                continue;
            };
            let settings = voice.settings;
            let mut gain = self.buses[settings.bus.index()];
            let mut pan = 0.;
            let mut doppler = 1.;
            if let Some(source) = settings.spatial {
                let delta = sub(source.position, listener.position);
                let distance = length(delta);
                if !distance.is_finite() {
                    gain = 0.;
                } else if distance > 1e-6 {
                    let dir = delta.map(|v| v / distance);
                    pan = dot(dir, listener.right).clamp(-1., 1.);
                    let t = ((distance - source.min_distance)
                        / (source.max_distance - source.min_distance))
                        .clamp(0., 1.);
                    gain *= (1. - t * t * (3. - 2. * t))
                        * (source.min_distance / distance.max(source.min_distance));
                    let radial = dot(sub(source.velocity, listener.velocity), dir);
                    doppler = doppler_ratio(radial);
                }
            }
            let angle = (pan + 1.) * std::f32::consts::FRAC_PI_4;
            let (right, left) = angle.sin_cos();
            let (rate, channels, frames) = voice.source.metadata();
            let step = f64::from(rate) / f64::from(self.rate) * f64::from(settings.pitch * doppler);
            // Exact silence can be skipped without introducing an audibility threshold.
            let silent = gain == 0.
                || (voice.gain == 0. && settings.gain == 0. && voice.ramp_remaining == 0);
            if silent {
                if !voice.virtualized {
                    voice.virtualized = match &voice.source {
                        VoiceSource::Stream(stream) => {
                            stream.try_set_suspended(true, voice.cursor as u64)
                        }
                        VoiceSource::Clip(_) => true,
                    };
                }
                let count = if settings.looping {
                    output.len() / 2
                } else {
                    ((frames as f64 - voice.cursor).max(0.) / step).ceil() as usize
                }
                .min(output.len() / 2);
                for _ in 0..count.min(voice.ramp_remaining as usize) {
                    voice.gain += (settings.gain - voice.gain) / voice.ramp_remaining as f32;
                    voice.ramp_remaining -= 1;
                }
                voice.cursor += step * count as f64;
                if settings.looping {
                    voice.cursor %= frames as f64;
                } else if voice.cursor >= frames as f64 {
                    slot.voice = None;
                }
                continue;
            }
            if voice.virtualized {
                if let VoiceSource::Stream(stream) = &voice.source {
                    if !stream.try_set_suspended(false, voice.cursor as u64) {
                        continue;
                    }
                }
                voice.virtualized = false;
            }
            let stream = match &voice.source {
                VoiceSource::Stream(stream) => Some(stream),
                VoiceSource::Clip(_) => None,
            };
            let mut buffer = if let Some(stream) = stream {
                let Some(buffer) = stream.try_buffer() else {
                    continue;
                };
                Some(buffer)
            } else {
                None
            };
            let samples = match &voice.source {
                VoiceSource::Clip(clip) => Some(clip.samples()),
                VoiceSource::Stream(_) => None,
            };
            for frame in output.as_chunks_mut::<2>().0 {
                if voice.cursor >= frames as f64 {
                    if settings.looping {
                        voice.cursor %= frames as f64;
                    } else {
                        break;
                    }
                }
                let i = voice.cursor as u64;
                let j = if i + 1 < frames {
                    i + 1
                } else if settings.looping
                    && (stream.is_none()
                        || buffer.as_ref().is_some_and(|b| b.sample(0, 0).is_some()))
                {
                    0
                } else {
                    i
                };
                let t = (voice.cursor - i as f64) as f32;
                let sample = |index: u64, channel: usize| {
                    if let Some(samples) = samples {
                        samples.get(index as usize * channels + channel).copied()
                    } else {
                        buffer.as_ref()?.sample(index, channel)
                    }
                };
                // The next frame may belong to a block still being read.
                let mut values = [0.; 2];
                let mut ready = true;
                for (channel, value) in values.iter_mut().take(channels).enumerate() {
                    match (sample(i, channel), sample(j, channel)) {
                        (Some(a), Some(b)) => *value = a * (1. - t) + b * t,
                        _ => {
                            ready = false;
                            break;
                        }
                    }
                }
                if !ready {
                    break;
                }
                let read = |channel: usize| values[channel];
                if voice.ramp_remaining > 0 {
                    voice.gain += (settings.gain - voice.gain) / voice.ramp_remaining as f32;
                    voice.ramp_remaining -= 1;
                }
                let voice_gain = gain * voice.gain;
                if settings.spatial.is_some() || channels == 1 {
                    let mono = if channels == 1 {
                        read(0)
                    } else {
                        (read(0) + read(1)) * 0.5
                    };
                    frame[0] += mono * voice_gain * left;
                    frame[1] += mono * voice_gain * right;
                } else {
                    frame[0] += read(0) * voice_gain * left * std::f32::consts::SQRT_2;
                    frame[1] += read(1) * voice_gain * right * std::f32::consts::SQRT_2;
                }
                voice.cursor += step;
            }
            if let (Some(stream), Some(buffer)) = (stream, buffer.as_mut()) {
                let cursor = if settings.looping {
                    voice.cursor % frames as f64
                } else {
                    voice.cursor.min(frames as f64)
                };
                stream.request(buffer, cursor as u64);
            }
            drop(buffer);
            if !settings.looping && voice.cursor >= frames as f64 {
                slot.voice = None;
            }
        }
        let target = [wet, feedback];
        if target != self.reverb_target {
            self.reverb_target = target;
            self.reverb_remaining = self.reverb_ramp_frames;
            if self.reverb_remaining == 0 {
                self.reverb_current = target;
            }
        }
        for frame in output.as_chunks_mut::<2>().0 {
            if self.reverb_remaining > 0 {
                for i in 0..2 {
                    self.reverb_current[i] += (self.reverb_target[i] - self.reverb_current[i])
                        / self.reverb_remaining as f32;
                }
                self.reverb_remaining -= 1;
                if self.reverb_remaining == 0 {
                    self.reverb_current = self.reverb_target;
                }
            }
            let [wet, feedback] = self.reverb_current;
            let delayed = self.delay[self.delay_cursor];
            self.delay[self.delay_cursor] = [
                frame[0] + delayed[1] * feedback,
                frame[1] + delayed[0] * feedback,
            ];
            self.delay_cursor = (self.delay_cursor + 1) % self.delay.len();
            for i in 0..2 {
                frame[i] = ((frame[i] + delayed[i] * wet) * self.master).clamp(-1., 1.);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_bus_preserves_fractional_loop_and_gain_ramp() {
        let clip = AudioClip::new(8_000, 1, (0..13).map(|i| i as f32 / 20.).collect()).unwrap();
        let mut reference = AudioMixer::new(16_000, 1).unwrap();
        let mut mixer = AudioMixer::new(16_000, 1).unwrap();
        let settings = VoiceSettings {
            looping: true,
            pitch: 1.5,
            ..Default::default()
        };
        let a = reference.play(clip.clone(), settings).unwrap();
        let b = mixer.play(clip, settings).unwrap();
        reference.set_gain_ramp(0.001).unwrap();
        mixer.set_gain_ramp(0.001).unwrap();
        let changed = VoiceSettings {
            gain: 0.3,
            ..settings
        };
        reference.update(a, changed).unwrap();
        mixer.update(b, changed).unwrap();
        mixer.set_bus(AudioBus::Effects, 0.).unwrap();
        let mut discarded = [0.; 70];
        let mut actual = [0.; 70];
        reference.render(&mut discarded).unwrap();
        mixer.render(&mut actual).unwrap();
        assert!(actual.iter().all(|v| *v == 0.));
        assert!(mixer.is_virtualized(b));
        mixer.set_bus(AudioBus::Effects, 1.).unwrap();
        reference.render(&mut discarded).unwrap();
        mixer.render(&mut actual).unwrap();
        assert!(!mixer.is_virtualized(b));
        for (x, y) in actual.iter().zip(discarded) {
            assert!((x - y).abs() < 1e-6, "{x} != {y}");
        }
        assert!(mixer.stop(b));
        assert!(!mixer.is_virtualized(b));
    }

    #[test]
    fn inaudible_spatial_voice_ends_and_can_reenter_range() {
        let clip = AudioClip::new(8_000, 1, vec![0.5; 8]).unwrap();
        let mut mixer = AudioMixer::new(8_000, 2).unwrap();
        let source = SpatialSource {
            position: [20., 0., 0.],
            velocity: [0.; 3],
            min_distance: 1.,
            max_distance: 10.,
        };
        let settings = VoiceSettings {
            spatial: Some(source),
            looping: true,
            ..Default::default()
        };
        let looping = mixer.play(clip.clone(), settings).unwrap();
        let once = mixer
            .play(
                clip,
                VoiceSettings {
                    looping: false,
                    ..settings
                },
            )
            .unwrap();
        mixer.render(&mut [0.; 16]).unwrap();
        assert!(mixer.is_virtualized(looping));
        assert!(!mixer.is_playing(once));
        mixer
            .update(
                looping,
                VoiceSettings {
                    spatial: Some(SpatialSource {
                        position: [0.; 3],
                        ..source
                    }),
                    ..settings
                },
            )
            .unwrap();
        let mut output = [0.; 4];
        mixer.render(&mut output).unwrap();
        assert!(!mixer.is_virtualized(looping));
        assert!(output.iter().all(|v| *v > 0.));
    }

    #[test]
    #[ignore = "release benchmark"]
    fn benchmark_virtual_voices() {
        let clip = AudioClip::new(48_000, 1, vec![0.25; 1024]).unwrap();
        let mut timings = Vec::new();
        for gain in [0.0001, 0.] {
            let mut mixer = AudioMixer::new(48_000, 512).unwrap();
            for _ in 0..512 {
                mixer
                    .play(
                        clip.clone(),
                        VoiceSettings {
                            looping: true,
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            mixer.set_bus(AudioBus::Effects, gain).unwrap();
            let mut samples = [0.; 512];
            mixer.render(&mut samples).unwrap();
            let mut runs = Vec::new();
            for _ in 0..5 {
                let start = std::time::Instant::now();
                for _ in 0..40 {
                    mixer.render(&mut samples).unwrap();
                    std::hint::black_box(&samples);
                }
                runs.push(start.elapsed());
            }
            runs.sort();
            timings.push(runs[2]);
        }
        eprintln!(
            "512 voices, 40 x 256 frames, near-silent {:?}, virtual {:?}",
            timings[0], timings[1]
        );
    }
    #[test]
    fn listener_motion_resets_on_teleports_and_invalid_intervals() {
        let mut motion = ListenerMotion::default();
        assert_eq!(motion.sample([0.; 3], 0.1), [0.; 3]);
        assert_eq!(motion.sample([1., 0., 0.], 0.1), [10., 0., 0.]);
        assert_eq!(motion.sample([500., 0., 0.], 0.1), [0.; 3]);
        assert_eq!(motion.sample([501., 0., 0.], f32::NAN), [0.; 3]);
        assert_eq!(motion.sample([f32::NAN, 0., 0.], 0.1), [0.; 3]);
        assert_eq!(motion.sample([1., 0., 0.], 0.1), [0.; 3]);
        motion.reset();
        assert_eq!(motion.sample([2., 0., 0.], 0.1), [0.; 3]);
    }

    #[test]
    fn doppler_is_bounded_for_sonic_and_supersonic_motion() {
        assert_eq!(doppler_ratio(0.), 1.);
        assert_eq!(doppler_ratio(-343.), 2.);
        assert_eq!(doppler_ratio(-1000.), 2.);
        assert_eq!(doppler_ratio(1000.), 0.5);
    }

    #[test]
    fn voice_gain_ramps_without_restarting_on_position_updates() {
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        mixer.set_gain_ramp(0.001).unwrap();
        let settings = VoiceSettings {
            looping: true,
            ..Default::default()
        };
        let handle = mixer
            .play(AudioClip::new(8_000, 1, vec![1.]).unwrap(), settings)
            .unwrap();
        let muted = VoiceSettings {
            gain: 0.,
            ..settings
        };
        mixer.update(handle, muted).unwrap();
        let mut output = [0.; 8];
        mixer.render(&mut output).unwrap();
        assert!(output[0] > output[6] && output[6] > 0.);
        mixer.update(handle, muted).unwrap();
        mixer.render(&mut output).unwrap();
        assert!(output[6].abs() < 1e-6);
        assert!(mixer.set_gain_ramp(f32::NAN).is_err());
    }
    #[test]
    fn reverb_transitions_continue_across_buffers_and_reverse() {
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        mixer.set_reverb_ramp(0.001).unwrap();
        mixer.set_reverb(1., 0.75).unwrap();
        mixer.render(&mut [0.; 8]).unwrap();
        assert!((mixer.reverb_current[0] - 0.5).abs() < 1e-5);
        mixer.render(&mut [0.; 8]).unwrap();
        assert_eq!(mixer.reverb_current, [1., 0.75]);
        mixer.set_reverb(0., 0.35).unwrap();
        mixer.render(&mut [0.; 8]).unwrap();
        assert!((mixer.reverb_current[0] - 0.5).abs() < 1e-5);
        mixer.set_reverb(1., 0.75).unwrap();
        mixer.render(&mut [0.; 16]).unwrap();
        assert_eq!(mixer.reverb_current, [1., 0.75]);
        assert!(mixer.set_reverb_ramp(f32::NAN).is_err());
        mixer.set_reverb_ramp(0.).unwrap();
        mixer.set_reverb(0., 0.35).unwrap();
        mixer.render(&mut [0.; 2]).unwrap();
        assert_eq!(mixer.reverb_current, [0., 0.35]);
    }

    #[test]
    fn zone_entry_and_exit_smooth_reverb() {
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        mixer.set_reverb_ramp(0.001).unwrap();
        mixer
            .set_zones(vec![AudioZone {
                center: [0.; 3],
                inner_radius: 1.,
                outer_radius: 2.,
                wet: 1.,
                feedback: 0.,
            }])
            .unwrap();
        mixer.render(&mut [0.; 8]).unwrap();
        assert!((mixer.reverb_current[0] - 0.5).abs() < 1e-5);
        mixer
            .set_listener(Listener {
                position: [3., 0., 0.],
                ..Default::default()
            })
            .unwrap();
        mixer.render(&mut [0.; 16]).unwrap();
        assert_eq!(mixer.reverb_current, [0., 0.35]);
    }

    #[test]
    fn listener_zone_controls_reverb_tail() {
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        mixer
            .set_zones(vec![AudioZone {
                center: [0.; 3],
                inner_radius: 1.,
                outer_radius: 2.,
                wet: 1.,
                feedback: 0.,
            }])
            .unwrap();
        mixer
            .play(
                AudioClip::new(8_000, 1, vec![1.]).unwrap(),
                VoiceSettings::default(),
            )
            .unwrap();
        let mut output = vec![0.; 1200];
        mixer.render(&mut output).unwrap();
        let delay = (8_000_f32 * 0.071) as usize * 2;
        assert!(output[delay] > 0.7);
        assert!(mixer
            .set_zones(vec![AudioZone {
                center: [0.; 3],
                inner_radius: 2.,
                outer_radius: 1.,
                wet: 1.,
                feedback: 0.
            }])
            .is_err());
    }
    #[test]
    fn spatial_pan_bus_and_stale_handles() {
        let clip = AudioClip::new(8_000, 1, vec![1.; 4]).unwrap();
        let mut mixer = AudioMixer::new(8_000, 1).unwrap();
        let settings = VoiceSettings {
            spatial: Some(SpatialSource {
                position: [1., 0., 0.],
                velocity: [0.; 3],
                min_distance: 1.,
                max_distance: 10.,
            }),
            ..Default::default()
        };
        let handle = mixer.play(clip.clone(), settings).unwrap();
        let mut out = [0.; 4];
        mixer.render(&mut out).unwrap();
        assert!(out[0].abs() < 1e-5 && (out[1] - 1.).abs() < 1e-5);
        mixer.render(&mut out).unwrap();
        let new = mixer.play(clip, VoiceSettings::default()).unwrap();
        assert!(!mixer.stop(handle));
        assert!(mixer.stop(new));
        mixer.set_bus(AudioBus::Effects, 0.).unwrap();
    }
    #[test]
    fn loops_and_resamples_without_allocating_output() {
        let mut m = AudioMixer::new(8_000, 2).unwrap();
        m.play(
            AudioClip::new(8_000, 1, vec![0., 1.]).unwrap(),
            VoiceSettings {
                pitch: 0.5,
                looping: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut out = [0.; 8];
        m.render(&mut out).unwrap();
        assert!((out[2] - 0.3535534).abs() < 1e-5);
        assert!(m.render(&mut [0.; 3]).is_err());
    }
}
