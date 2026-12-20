use std::sync::Arc;

/// Interleaved mono or stereo PCM in the range [-1, 1].
#[derive(Clone, Debug)]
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
