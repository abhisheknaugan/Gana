//! Session-only viewport resolution control using completed GPU measurements.
use gana_runtime::{DynamicResolution, ResolutionSettings};

#[derive(Default)]
pub struct AdaptivePreview {
    controller: Option<DynamicResolution>,
    ceiling: Option<f32>,
    last_sample: Option<u64>,
    extent: Option<[i32; 2]>,
}

impl AdaptivePreview {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn scale(&self) -> Option<f32> {
        self.controller.as_ref().map(DynamicResolution::scale)
    }

    pub fn resolve(&mut self, ceiling: f32, extent: [i32; 2], sample: Option<(u64, f64)>) -> f32 {
        let ceiling = if (0.5..=1.).contains(&ceiling) {
            ceiling
        } else {
            1.
        };
        if self.ceiling != Some(ceiling) || self.extent != Some(extent) {
            self.controller = DynamicResolution::new(ResolutionSettings {
                max_scale: ceiling,
                ..ResolutionSettings::default()
            });
            self.ceiling = Some(ceiling);
            self.extent = Some(extent);
            self.last_sample = None;
        }
        let controller = self
            .controller
            .as_mut()
            .expect("validated resolution settings");
        if let Some((sequence, ms)) = sample {
            if self.last_sample != Some(sequence) {
                self.last_sample = Some(sequence);
                controller.update(ms as f32);
            }
        }
        controller.scale()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_gpu_samples_do_not_drive_resolution() {
        let mut preview = AdaptivePreview::default();
        for _ in 0..100 {
            assert_eq!(preview.resolve(1., [1920, 1080], Some((1, 40.))), 1.);
        }
        for sequence in 2..=8 {
            preview.resolve(1., [1920, 1080], Some((sequence, 40.)));
        }
        assert_eq!(preview.resolve(1., [1920, 1080], Some((9, 40.))), 0.9375);
        assert_eq!(preview.resolve(1., [1280, 720], None), 1.);
        assert_eq!(preview.resolve(0.75, [1280, 720], None), 0.75);
        preview.reset();
        assert_eq!(preview.resolve(1., [1920, 1080], None), 1.);
    }
}
