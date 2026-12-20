//! Frame-time based resolution control. The renderer applies the returned scale.

#[derive(Clone, Copy, Debug)]
pub struct ResolutionSettings {
    pub target_ms: f32,
    pub min_scale: f32,
    pub max_scale: f32,
    pub step: f32,
    pub settle_frames: u32,
}

impl Default for ResolutionSettings {
    fn default() -> Self {
        Self {
            target_ms: 16.67,
            min_scale: 0.5,
            max_scale: 1.0,
            step: 0.0625,
            settle_frames: 8,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DynamicResolution {
    settings: ResolutionSettings,
    scale: f32,
    average_ms: Option<f32>,
    direction: i8,
    stable: u32,
}

impl DynamicResolution {
    pub fn new(settings: ResolutionSettings) -> Option<Self> {
        if !settings.target_ms.is_finite()
            || settings.target_ms <= 0.0
            || !settings.min_scale.is_finite()
            || !settings.max_scale.is_finite()
            || settings.min_scale <= 0.0
            || settings.max_scale > 1.0
            || settings.min_scale > settings.max_scale
            || !settings.step.is_finite()
            || settings.step <= 0.0
            || settings.step > 1.0
            || settings.settle_frames == 0
        {
            return None;
        }
        Some(Self {
            settings,
            scale: settings.max_scale,
            average_ms: None,
            direction: 0,
            stable: 0,
        })
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Reset timing history after a scene change or a display resize.
    pub fn reset_history(&mut self) {
        self.average_ms = None;
        self.direction = 0;
        self.stable = 0;
    }

    /// Supply measured GPU time when available. Invalid samples leave the controller unchanged.
    pub fn update(&mut self, frame_ms: f32) -> bool {
        if !frame_ms.is_finite() || frame_ms <= 0.0 {
            return false;
        }
        let avg = self
            .average_ms
            .map_or(frame_ms, |old| old * 0.8 + frame_ms * 0.2);
        self.average_ms = Some(avg);
        let direction = if avg > self.settings.target_ms * 1.05 {
            -1
        } else if avg < self.settings.target_ms * 0.85 {
            1
        } else {
            0
        };
        if direction == 0 || direction != self.direction {
            self.direction = direction;
            self.stable = 0;
        }
        if direction == 0 {
            return false;
        }
        self.stable = self.stable.saturating_add(1);
        if self.stable < self.settings.settle_frames {
            return false;
        }
        self.stable = 0;
        let next = (self.scale + f32::from(direction) * self.settings.step)
            .clamp(self.settings.min_scale, self.settings.max_scale);
        if next == self.scale {
            return false;
        }
        self.scale = next;
        true
    }

    /// Render dimensions never become zero, even for very small surfaces.
    pub fn extent(&self, width: u32, height: u32) -> Option<[u32; 2]> {
        if width == 0 || height == 0 {
            return None;
        }
        Some([
            (width as f32 * self.scale).round().max(1.0) as u32,
            (height as f32 * self.scale).round().max(1.0) as u32,
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sustained_load_changes_scale_and_recovers() {
        let mut c = DynamicResolution::new(ResolutionSettings {
            settle_frames: 2,
            ..Default::default()
        })
        .unwrap();
        for _ in 0..100 {
            c.update(40.0);
        }
        assert_eq!(c.scale(), 0.5);
        assert_eq!(c.extent(1920, 1080), Some([960, 540]));
        for _ in 0..200 {
            c.update(8.0);
        }
        assert_eq!(c.scale(), 1.0);
        assert_eq!(c.extent(0, 1080), None);
    }

    #[test]
    fn noise_and_bad_samples_do_not_resize() {
        let mut c = DynamicResolution::new(ResolutionSettings::default()).unwrap();
        for ms in [16.0, 17.0, f32::NAN, -1.0, 0.0]
            .into_iter()
            .cycle()
            .take(100)
        {
            assert!(!c.update(ms));
        }
        assert!(DynamicResolution::new(ResolutionSettings {
            step: 0.0,
            ..Default::default()
        })
        .is_none());
        c.reset_history();
        assert_eq!(c.scale(), 1.0);
    }
}
