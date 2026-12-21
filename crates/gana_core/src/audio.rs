use std::sync::Arc;

/// Interleaved mono or stereo PCM in the range [-1, 1].
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    sample_rate: u32,
    channels: u16,
    samples: Arc<[f32]>,
}

impl AudioClip {
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Result<Self, String> {
        if !(8_000..=192_000).contains(&sample_rate)
            || !(1..=2).contains(&channels)
            || samples.is_empty()
            || samples.len() > 64 * 1024 * 1024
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
        })
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> usize {
        usize::from(self.channels)
    }
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels()
    }
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }
}

/// An embedded clip shared by scene emitters.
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

pub const MAX_SCENE_AUDIO_SAMPLES: usize = 2_000_000;
pub const MAX_AUDIO_EMITTERS: usize = 1024;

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
        if self.audio_clips.len() > MAX_AUDIO_EMITTERS
            || self.audio_emitters.len() > MAX_AUDIO_EMITTERS
            || self.audio_zones.len() > 128
        {
            return Err("Too many scene audio entries".into());
        }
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
        if samples > MAX_SCENE_AUDIO_SAMPLES {
            return Err("Scene audio sample limit exceeded".into());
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
