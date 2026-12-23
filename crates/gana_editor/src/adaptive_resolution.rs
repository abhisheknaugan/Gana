//! Session-only viewport resolution control using completed GPU measurements.
use gana_runtime::{DynamicResolution, ResolutionSettings};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdaptiveTarget {
    Fps30,
    #[default]
    Fps60,
    Fps120,
}

impl AdaptiveTarget {
    pub fn fps(self) -> u32 {
        match self {
            Self::Fps30 => 30,
            Self::Fps60 => 60,
            Self::Fps120 => 120,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Fps30 => Self::Fps60,
            Self::Fps60 => Self::Fps120,
            Self::Fps120 => Self::Fps30,
        }
    }
}

pub fn preview_label(
    status: crate::gpu_timing::Status,
    scale: f32,
    target: AdaptiveTarget,
    fallback: bool,
) -> String {
    if fallback {
        return "Adaptive resolution / render target unavailable".into();
    }
    match status {
        crate::gpu_timing::Status::Unavailable => {
            "Adaptive resolution / GPU timing unavailable".into()
        }
        crate::gpu_timing::Status::Pending => "Adaptive resolution / waiting for GPU timing".into(),
        crate::gpu_timing::Status::Ready(_) => format!(
            "Adaptive resolution / {:.0}% / {} FPS target",
            scale * 100.,
            target.fps()
        ),
    }
}

#[derive(Default)]
pub struct AdaptivePreview {
    controller: Option<DynamicResolution>,
    ceiling: Option<f32>,
    last_sample: Option<u64>,
    extent: Option<[i32; 2]>,
    target: Option<AdaptiveTarget>,
}

impl AdaptivePreview {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn scale(&self) -> Option<f32> {
        self.controller.as_ref().map(DynamicResolution::scale)
    }

    pub fn resolve(
        &mut self,
        ceiling: f32,
        extent: [i32; 2],
        target: AdaptiveTarget,
        sample: Option<(u64, f64)>,
    ) -> f32 {
        let ceiling = if (0.5..=1.).contains(&ceiling) {
            ceiling
        } else {
            1.
        };
        if self.ceiling != Some(ceiling)
            || self.extent != Some(extent)
            || self.target != Some(target)
        {
            self.controller = DynamicResolution::new(ResolutionSettings {
                max_scale: ceiling,
                target_ms: 1000. / target.fps() as f32,
                ..ResolutionSettings::default()
            });
            self.ceiling = Some(ceiling);
            self.extent = Some(extent);
            self.target = Some(target);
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
            assert_eq!(
                preview.resolve(1., [1920, 1080], AdaptiveTarget::Fps60, Some((1, 40.))),
                1.
            );
        }
        for sequence in 2..=8 {
            preview.resolve(
                1.,
                [1920, 1080],
                AdaptiveTarget::Fps60,
                Some((sequence, 40.)),
            );
        }
        assert_eq!(
            preview.resolve(1., [1920, 1080], AdaptiveTarget::Fps60, Some((9, 40.))),
            0.9375
        );
        assert_eq!(
            preview.resolve(1., [1280, 720], AdaptiveTarget::Fps60, None),
            1.
        );
        assert_eq!(
            preview.resolve(0.75, [1280, 720], AdaptiveTarget::Fps60, None),
            0.75
        );
        preview.reset();
        assert_eq!(
            preview.resolve(1., [1920, 1080], AdaptiveTarget::Fps60, None),
            1.
        );
    }

    #[test]
    fn target_changes_reset_history_and_use_the_selected_budget() {
        let mut preview = AdaptivePreview::default();
        for seq in 1..=20 {
            assert_eq!(
                preview.resolve(1., [800, 600], AdaptiveTarget::Fps30, Some((seq, 20.))),
                1.
            );
        }
        for seq in 21..=28 {
            preview.resolve(1., [800, 600], AdaptiveTarget::Fps120, Some((seq, 20.)));
        }
        assert_eq!(preview.scale(), Some(0.9375));
        assert_eq!(
            preview.resolve(1., [800, 600], AdaptiveTarget::Fps60, None),
            1.
        );
    }

    #[test]
    fn preview_labels_explain_missing_measurements_and_targets() {
        use crate::gpu_timing::{GpuSample, Status};
        assert!(
            preview_label(Status::Unavailable, 1., AdaptiveTarget::Fps60, false)
                .contains("GPU timing unavailable")
        );
        assert!(
            preview_label(Status::Pending, 1., AdaptiveTarget::Fps60, false).contains("waiting")
        );
        assert!(preview_label(
            Status::Ready(GpuSample::default()),
            0.75,
            AdaptiveTarget::Fps30,
            false
        )
        .contains("75% / 30 FPS"));
        assert!(
            preview_label(Status::Pending, 1., AdaptiveTarget::Fps60, true)
                .contains("render target unavailable")
        );
    }
}
