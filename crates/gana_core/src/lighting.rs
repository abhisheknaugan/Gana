#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadowQuality {
    Low,
    #[default]
    Medium,
    High,
}
impl ShadowQuality {
    pub fn resolution(self) -> i32 {
        match self {
            Self::Low => 512,
            Self::Medium => 1024,
            Self::High => 2048,
        }
    }
}

/// Scene-wide directional light. Direction points from surfaces toward the light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneLighting {
    pub direction: [f32; 3],
    pub intensity: f32,
    pub ambient: f32,
    /// Preview exposure in exposure-value stops.
    pub exposure: f32,
    pub shadows: bool,
    pub shadow_quality: ShadowQuality,
}

impl Default for SceneLighting {
    fn default() -> Self {
        Self {
            direction: [0.35, 0.8, 0.5],
            intensity: 1.,
            ambient: 0.18,
            exposure: 0.,
            shadows: true,
            shadow_quality: ShadowQuality::default(),
        }
    }
}
impl SceneLighting {
    pub fn values(self) -> [f32; 5] {
        [
            self.direction[0],
            self.direction[1],
            self.direction[2],
            self.intensity,
            self.ambient,
        ]
    }
    pub fn from_values(v: [f32; 5]) -> Result<Self, String> {
        let light = Self {
            direction: [v[0], v[1], v[2]],
            intensity: v[3],
            ambient: v[4],
            exposure: 0.,
            shadows: true,
            shadow_quality: ShadowQuality::default(),
        };
        light.validate()?;
        Ok(light)
    }
    pub fn validate(self) -> Result<(), String> {
        if !self
            .direction
            .iter()
            .all(|v| v.is_finite() && (-1.0..=1.0).contains(v))
            || self.direction.iter().map(|v| v * v).sum::<f32>() < 1e-8
            || !(0.0..=8.0).contains(&self.intensity)
            || !(0.0..=1.0).contains(&self.ambient)
            || !(-8.0..=8.0).contains(&self.exposure)
        {
            return Err("Light direction must be nonzero with components from -1 to 1, intensity 0 to 8, ambient 0 to 1 and exposure -8 to 8".into());
        }
        Ok(())
    }
}
