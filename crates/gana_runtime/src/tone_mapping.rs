//! Reference exposure and highlight compression for linear HDR colors.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToneMapper {
    exposure: f32,
}

impl ToneMapper {
    pub fn new(exposure: f32) -> Result<Self, String> {
        if !(-8.0..=8.0).contains(&exposure) {
            return Err("Exposure must be between -8 and 8 EV".into());
        }
        Ok(Self { exposure })
    }

    pub fn exposure(self) -> f32 {
        self.exposure
    }

    /// Compress highlights by their peak, preserving linear RGB ratios.
    pub fn map_linear(self, hdr: [f32; 3]) -> Result<[f32; 3], String> {
        if !hdr.iter().all(|v| v.is_finite() && *v >= 0.) {
            return Err("HDR color must be finite and nonnegative".into());
        }
        let rgb = hdr.map(|v| f64::from(v) * f64::from(self.exposure).exp2());
        let peak = rgb.into_iter().fold(0.0_f64, f64::max);
        let scale = if peak > 0.8 {
            (0.8 + 0.2 * (1. - (-(peak - 0.8) / 0.2).exp())) / peak
        } else {
            1.
        };
        Ok(rgb.map(|v| (v * scale).clamp(0., 1.) as f32))
    }

    /// Encode the tone-mapped result for an sRGB display.
    pub fn map_srgb(self, hdr: [f32; 3]) -> Result<[f32; 3], String> {
        Ok(self.map_linear(hdr)?.map(|v| {
            if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1. / 2.4) - 0.055
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exposure_and_highlights_preserve_ratios() {
        let map = ToneMapper::new(1.).unwrap();
        assert_eq!(map.map_linear([0.1, 0.2, 0.3]).unwrap(), [0.2, 0.4, 0.6]);
        let rgb = map.map_linear([2., 1., 0.5]).unwrap();
        assert!(rgb[0] <= 1. && rgb[0] > 0.99);
        assert!((rgb[0] - rgb[1] * 2.).abs() < 1e-6);
        assert!((rgb[1] - rgb[2] * 2.).abs() < 1e-6);
        assert!(ToneMapper::new(f32::NAN).is_err());
        assert!(map.map_linear([-1., 0., 0.]).is_err());
    }
    #[test]
    fn srgb_handles_dark_and_white_values() {
        let map = ToneMapper::default();
        let rgb = map.map_srgb([0., 0.001, 0.8]).unwrap();
        assert_eq!(rgb[0], 0.);
        assert!((rgb[1] - 0.01292).abs() < 1e-6);
        let white = map.map_srgb([1.; 3]).unwrap();
        assert!(white[2] > 0.95 && white[2] < 1.);
    }
}
