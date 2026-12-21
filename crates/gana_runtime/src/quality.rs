//! Starting budgets for different hardware targets. Projects can override each value.
use crate::{ResolutionSettings, StreamConfig};
use gana_core::ShadowQuality;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityTier {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug)]
pub struct QualitySettings {
    pub shadow: ShadowQuality,
    pub texture_bytes: usize,
    pub world_serialized_bytes: u64,
    pub world_decoded_bytes: u64,
    pub streaming: StreamConfig,
    pub resolution: ResolutionSettings,
}

impl QualityTier {
    pub fn settings(self) -> QualitySettings {
        let (shadow, texture_mb, world_mb, distance, resident, flight, min_scale) = match self {
            Self::Low => (ShadowQuality::Low, 64, 64, 100.0, 32, 2, 0.5),
            Self::Medium => (ShadowQuality::Medium, 128, 128, 180.0, 64, 4, 0.6),
            Self::High => (ShadowQuality::High, 256, 256, 300.0, 128, 8, 0.75),
        };
        QualitySettings {
            shadow,
            texture_bytes: texture_mb * 1024 * 1024,
            world_serialized_bytes: world_mb * 1024 * 1024,
            world_decoded_bytes: world_mb * 2 * 1024 * 1024,
            streaming: StreamConfig {
                load_distance: distance,
                unload_distance: distance * 1.25,
                max_resident: resident,
                max_in_flight: flight,
            },
            resolution: ResolutionSettings {
                min_scale,
                ..Default::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DynamicResolution;

    #[test]
    fn presets_have_valid_and_increasing_budgets() {
        let tiers =
            [QualityTier::Low, QualityTier::Medium, QualityTier::High].map(QualityTier::settings);
        for s in tiers {
            assert!(DynamicResolution::new(s.resolution).is_some());
            assert!(s.streaming.unload_distance >= s.streaming.load_distance);
            assert!(s.streaming.max_in_flight <= s.streaming.max_resident);
        }
        assert!(tiers
            .windows(2)
            .all(|p| p[0].texture_bytes < p[1].texture_bytes
                && p[0].world_serialized_bytes < p[1].world_serialized_bytes));
        assert!(tiers
            .windows(2)
            .all(|p| p[0].world_decoded_bytes < p[1].world_decoded_bytes));
    }
}
