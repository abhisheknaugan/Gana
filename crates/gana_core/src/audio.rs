use std::sync::Arc;

/// Seekable interleaved PCM source. Reads occur on a background worker.
pub trait PcmSource: Send + 'static {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> usize;
    fn frames(&self) -> u64;
    /// Read complete frames starting at `frame` into an interleaved buffer.
    fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String>;
}

impl PcmSource for Box<dyn PcmSource> {
    fn sample_rate(&self) -> u32 {
        (**self).sample_rate()
    }
    fn channels(&self) -> usize {
        (**self).channels()
    }
    fn frames(&self) -> u64 {
        (**self).frames()
    }
    fn read_frames(&mut self, frame: u64, output: &mut [f32]) -> Result<usize, String> {
        (**self).read_frames(frame, output)
    }
}

/// Project-relative audio product and the decoded metadata recorded at attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioStreamReference {
    pub path: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    /// SHA-256 of the source product. Older scenes may omit it.
    pub fingerprint: Option<[u8; 32]>,
}

impl AudioStreamReference {
    pub fn validate(&self) -> Result<(), String> {
        if self.path.is_empty()
            || self.path.len() > 4096
            || self.path.chars().any(char::is_control)
            || self.path.contains(['\\', ':', '\0'])
            || !self
                .path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
            || !["wav", "ogg", "oga"].iter().any(|ext| {
                self.path
                    .rsplit_once('.')
                    .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(ext))
            })
            || !(8_000..=192_000).contains(&self.sample_rate)
            || !(1..=2).contains(&self.channels)
            || self.frames == 0
            || self.frames > (1u64 << 53)
            || usize::try_from(self.frames).is_err()
        {
            return Err("Invalid project-relative audio stream reference".into());
        }
        Ok(())
    }
}

/// Resident PCM or a project-relative stream reference with decoded metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    sample_rate: u32,
    channels: u16,
    samples: Arc<[f32]>,
    stream: Option<AudioStreamReference>,
}

impl AudioClip {
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Result<Self, String> {
        if !(8_000..=192_000).contains(&sample_rate)
            || !(1..=2).contains(&channels)
            || samples.is_empty()
            || !samples.len().is_multiple_of(usize::from(channels))
            || samples
                .iter()
                .any(|v| !v.is_finite() || !(-1. ..=1.).contains(v))
        {
            return Err("Invalid audio PCM data".into());
        }
        Ok(Self {
            sample_rate,
            channels,
            samples: samples.into(),
            stream: None,
        })
    }
    pub fn from_stream(reference: AudioStreamReference) -> Result<Self, String> {
        reference.validate()?;
        Ok(Self {
            sample_rate: reference.sample_rate,
            channels: reference.channels,
            samples: Arc::from([]),
            stream: Some(reference),
        })
    }
    pub fn stream_reference(&self) -> Option<&AudioStreamReference> {
        self.stream.as_ref()
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> usize {
        usize::from(self.channels)
    }
    pub fn samples(&self) -> &[f32] {
        // Stream references have no resident samples. Resolve them through a PcmSource.
        &self.samples
    }
    pub fn frames(&self) -> usize {
        self.stream.as_ref().map_or_else(
            || self.samples.len() / self.channels(),
            |s| s.frames as usize,
        )
    }
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }
}

/// A resident or streamed clip shared by scene emitters.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneAudioClip {
    pub id: u64,
    pub clip: AudioClip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneAudioBus {
    Effects,
    Music,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioStart {
    SceneStart,
    Interact,
}

/// Playback attached to a scene object. Distances are in world units.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioEmitter {
    pub object: u64,
    pub clip: u64,
    pub bus: SceneAudioBus,
    pub start: AudioStart,
    pub gain: f32,
    pub pitch: f32,
    pub looping: bool,
    pub spatial: bool,
    pub min_distance: f32,
    pub max_distance: f32,
}

impl Default for AudioEmitter {
    fn default() -> Self {
        Self {
            object: 0,
            clip: 0,
            bus: SceneAudioBus::Effects,
            start: AudioStart::SceneStart,
            gain: 1.,
            pitch: 1.,
            looping: false,
            spatial: true,
            min_distance: 1.,
            max_distance: 20.,
        }
    }
}

impl AudioEmitter {
    pub fn validate(&self) -> Result<(), String> {
        if !self.gain.is_finite()
            || !(0. ..=4.).contains(&self.gain)
            || !self.pitch.is_finite()
            || !(0.125..=8.).contains(&self.pitch)
            || !self.min_distance.is_finite()
            || !self.max_distance.is_finite()
            || self.min_distance <= 0.
            || self.max_distance <= self.min_distance
            || self.max_distance > 1e6
        {
            return Err("Invalid audio emitter settings".into());
        }
        Ok(())
    }
}

/// Spherical reverb zone centered on a scene object. Radii are world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneAudioZone {
    pub object: u64,
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub wet: f32,
    pub feedback: f32,
}

impl SceneAudioZone {
    pub fn validate(self) -> Result<(), String> {
        if self.object == 0
            || !self.inner_radius.is_finite()
            || !self.outer_radius.is_finite()
            || self.inner_radius < 0.
            || self.outer_radius <= self.inner_radius
            || self.outer_radius > 1e6
            || !(0. ..=1.).contains(&self.wet)
            || !(0. ..=0.95).contains(&self.feedback)
        {
            return Err("Invalid scene audio zone".into());
        }
        Ok(())
    }
}

impl crate::Scene {
    pub fn validate_audio(&self) -> Result<(), String> {
        use std::collections::HashSet;
        let mut clips = HashSet::new();
        let mut samples = 0usize;
        for clip in &self.audio_clips {
            if !clips.insert(clip.id) {
                return Err("Duplicate audio clip ID".into());
            }
            samples = samples
                .checked_add(clip.clip.samples().len())
                .ok_or("Audio size overflow")?;
        }
        let objects: HashSet<_> = self.objects.iter().map(|o| o.id).collect();
        let mut zones = HashSet::new();
        for zone in &self.audio_zones {
            zone.validate()?;
            if !objects.contains(&zone.object) || !zones.insert(zone.object) {
                return Err("Invalid or duplicate audio zone reference".into());
            }
        }
        let mut emitters = HashSet::new();
        for emitter in &self.audio_emitters {
            emitter.validate()?;
            if !objects.contains(&emitter.object)
                || !clips.contains(&emitter.clip)
                || !emitters.insert(emitter.object)
            {
                return Err("Invalid or duplicate audio emitter reference".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_pcm_layout_and_values() {
        assert!(AudioClip::new(48_000, 2, vec![0.]).is_err());
        assert!(AudioClip::new(48_000, 1, vec![f32::NAN]).is_err());
        assert_eq!(
            AudioClip::new(8_000, 1, vec![0.; 8_000])
                .unwrap()
                .duration(),
            1.
        );
    }
}
