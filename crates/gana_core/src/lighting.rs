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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Antialiasing {
    #[default]
    Off,
    FxaaLow,
    FxaaHigh,
}
impl Antialiasing {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::FxaaLow => "fxaa-low",
            Self::FxaaHigh => "fxaa-high",
        }
    }
    pub fn from_name(name: &str) -> Result<Self, String> {
        match name {
            "off" => Ok(Self::Off),
            "fxaa-low" => Ok(Self::FxaaLow),
            "fxaa-high" => Ok(Self::FxaaHigh),
            _ => Err("Invalid antialiasing mode".into()),
        }
    }
}

/// Viewport quality presets. Individual settings remain editable afterward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderQuality {
    Performance,
    Balanced,
    Quality,
}

/// Scene-wide viewport post-processing settings in linear HDR space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostProcessing {
    pub bloom: bool,
    pub threshold: f32,
    pub strength: f32,
    pub antialiasing: Antialiasing,
    /// Internal viewport resolution relative to the output resolution.
    pub render_scale: f32,
}
impl Default for PostProcessing {
    fn default() -> Self {
        Self {
            bloom: true,
            threshold: 0.8,
            strength: 0.6,
            antialiasing: Antialiasing::Off,
            render_scale: 1.,
        }
    }
}
impl PostProcessing {
    pub fn validate(self) -> Result<(), String> {
        if !(0.1..=8.).contains(&self.threshold) || !(0.0..=2.).contains(&self.strength) {
            return Err("Bloom threshold must be 0.1 to 8 and strength 0 to 2".into());
        }
        if !(0.5..=1.).contains(&self.render_scale) {
            return Err("Render scale must be 0.5 to 1".into());
        }
        Ok(())
    }
    pub fn with_quality(mut self, quality: RenderQuality) -> Self {
        let (bloom, antialiasing, render_scale) = match quality {
            RenderQuality::Performance => (false, Antialiasing::FxaaLow, 0.75),
            RenderQuality::Balanced => (true, Antialiasing::FxaaLow, 1.),
            RenderQuality::Quality => (true, Antialiasing::FxaaHigh, 1.),
        };
        self.bloom = bloom;
        self.antialiasing = antialiasing;
        self.render_scale = render_scale;
        self
    }
    pub fn matches_quality(self, quality: RenderQuality) -> bool {
        self == self.with_quality(quality)
    }
    pub fn needs_hdr_target(self) -> bool {
        self.bloom || self.antialiasing != Antialiasing::Off || self.render_scale < 1.
    }
    pub fn target_size(self, width: i32, height: i32) -> (i32, i32) {
        let scale = if (0.5..=1.).contains(&self.render_scale) {
            self.render_scale
        } else {
            1.
        };
        (
            ((width.max(1) as f32 * scale).round() as i32).max(1),
            ((height.max(1) as f32 * scale).round() as i32).max(1),
        )
    }
}

/// Linear RGB colors for the procedural environment and its specular response.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvironmentLighting {
    pub sky: [f32; 3],
    pub ground: [f32; 3],
    pub reflection: f32,
    pub background: bool,
}

impl Default for EnvironmentLighting {
    fn default() -> Self {
        Self {
            sky: [0.90, 0.96, 1.0],
            ground: [0.42, 0.39, 0.36],
            reflection: 1.0,
            background: false,
        }
    }
}

impl EnvironmentLighting {
    pub fn sunset() -> Self {
        Self {
            sky: [1.0, 0.48, 0.22],
            ground: [0.28, 0.16, 0.12],
            reflection: 1.0,
            background: false,
        }
    }
    pub fn night() -> Self {
        Self {
            sky: [0.12, 0.22, 0.55],
            ground: [0.035, 0.045, 0.09],
            reflection: 1.0,
            background: false,
        }
    }
    pub fn values(self) -> [f32; 7] {
        [
            self.sky[0],
            self.sky[1],
            self.sky[2],
            self.ground[0],
            self.ground[1],
            self.ground[2],
            self.reflection,
        ]
    }
    pub fn from_values(v: [f32; 7]) -> Result<Self, String> {
        let env = Self {
            sky: [v[0], v[1], v[2]],
            ground: [v[3], v[4], v[5]],
            reflection: v[6],
            background: false,
        };
        env.validate()?;
        Ok(env)
    }
    pub fn validate(self) -> Result<(), String> {
        if !self
            .sky
            .iter()
            .chain(self.ground.iter())
            .all(|v| (0.0..=1.0).contains(v))
            || !(0.0..=4.0).contains(&self.reflection)
        {
            return Err("Environment RGB must be 0 to 1 and reflection strength 0 to 4".into());
        }
        Ok(())
    }
}

/// Exponential height fog in world units. Zero density disables the effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSettings {
    pub color: [f32; 3],
    pub density: f32,
    pub base_height: f32,
    pub falloff: f32,
}

impl Default for FogSettings {
    fn default() -> Self {
        Self {
            color: [0.55, 0.68, 0.8],
            density: 0.,
            base_height: 0.,
            falloff: 0.02,
        }
    }
}

impl FogSettings {
    pub fn values(self) -> [f32; 6] {
        [
            self.color[0],
            self.color[1],
            self.color[2],
            self.density,
            self.base_height,
            self.falloff,
        ]
    }
    pub fn from_values(v: [f32; 6]) -> Result<Self, String> {
        let fog = Self {
            color: [v[0], v[1], v[2]],
            density: v[3],
            base_height: v[4],
            falloff: v[5],
        };
        fog.validate()?;
        Ok(fog)
    }
    pub fn validate(self) -> Result<(), String> {
        if !self.color.iter().all(|v| (0.0..=1.0).contains(v))
            || !(0.0..=1.0).contains(&self.density)
            || !self.base_height.is_finite()
            || !(0.0..=1.0).contains(&self.falloff)
        {
            return Err(
                "Fog requires RGB, density and falloff from 0 to 1 and a finite height".into(),
            );
        }
        Ok(())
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
    pub environment: EnvironmentLighting,
    pub fog: FogSettings,
    /// Procedural cloud coverage, from clear to overcast.
    pub cloud_coverage: f32,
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
            environment: EnvironmentLighting::default(),
            fog: FogSettings::default(),
            cloud_coverage: 0.5,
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
            environment: EnvironmentLighting::default(),
            fog: FogSettings::default(),
            cloud_coverage: 0.5,
        };
        light.validate()?;
        Ok(light)
    }
    pub fn validate(self) -> Result<(), String> {
        self.environment.validate()?;
        self.fog.validate()?;
        if !(0.0..=1.0).contains(&self.cloud_coverage) {
            return Err("Cloud coverage must be between 0 and 1".into());
        }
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

/// A local, unshadowed point light in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
}

/// Scene storage limit. The preview selects a smaller set per camera frame.
pub const MAX_POINT_LIGHTS: usize = 4096;

impl Default for PointLight {
    fn default() -> Self {
        Self {
            position: [0., 2., 0.],
            color: [1.; 3],
            intensity: 8.,
            radius: 10.,
        }
    }
}

impl PointLight {
    pub fn values(self) -> [f32; 8] {
        [
            self.position[0],
            self.position[1],
            self.position[2],
            self.color[0],
            self.color[1],
            self.color[2],
            self.intensity,
            self.radius,
        ]
    }

    pub fn from_values(v: [f32; 8]) -> Result<Self, String> {
        let light = Self {
            position: [v[0], v[1], v[2]],
            color: [v[3], v[4], v[5]],
            intensity: v[6],
            radius: v[7],
        };
        light.validate()?;
        Ok(light)
    }

    pub fn validate(self) -> Result<(), String> {
        if !self
            .position
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1_000_000.)
            || !self.color.iter().all(|v| (0.0..=1.0).contains(v))
            || !(0.0..=100_000.).contains(&self.intensity)
            || !(0.01..=10_000.).contains(&self.radius)
        {
            return Err("Point light requires finite position, RGB 0 to 1, intensity 0 to 100000 and radius 0.01 to 10000".into());
        }
        Ok(())
    }
}

/// A local cone light. Direction points out of the light in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotLight {
    pub point: PointLight,
    pub direction: [f32; 3],
    /// Half angles in degrees.
    pub inner_angle: f32,
    pub outer_angle: f32,
}

pub const MAX_SPOT_LIGHTS: usize = 4096;

impl Default for SpotLight {
    fn default() -> Self {
        Self {
            point: PointLight::default(),
            direction: [0., -1., 0.],
            inner_angle: 20.,
            outer_angle: 30.,
        }
    }
}

impl SpotLight {
    pub fn values(self) -> [f32; 13] {
        let p = self.point.values();
        [
            p[0],
            p[1],
            p[2],
            p[3],
            p[4],
            p[5],
            p[6],
            p[7],
            self.direction[0],
            self.direction[1],
            self.direction[2],
            self.inner_angle,
            self.outer_angle,
        ]
    }

    pub fn from_values(v: [f32; 13]) -> Result<Self, String> {
        let light = Self {
            point: PointLight::from_values(v[..8].try_into().unwrap())?,
            direction: [v[8], v[9], v[10]],
            inner_angle: v[11],
            outer_angle: v[12],
        };
        light.validate()?;
        Ok(light)
    }

    pub fn validate(self) -> Result<(), String> {
        self.point.validate()?;
        if !self
            .direction
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1.)
            || self.direction.iter().map(|v| v * v).sum::<f32>() < 1e-8
            || !(0.0..89.0).contains(&self.inner_angle)
            || !(0.01..=89.0).contains(&self.outer_angle)
            || self.inner_angle >= self.outer_angle
        {
            return Err("Spot direction must be nonzero and within -1 to 1; cone angles must satisfy 0 <= inner < outer <= 89".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod post_tests {
    use super::*;

    #[test]
    fn quality_presets_preserve_tuning_and_scale_targets() {
        let base = PostProcessing {
            threshold: 2.,
            strength: 1.5,
            ..Default::default()
        };
        let fast = base.with_quality(RenderQuality::Performance);
        assert!(!fast.bloom);
        assert_eq!(fast.antialiasing, Antialiasing::FxaaLow);
        assert_eq!(fast.target_size(1920, 1080), (1440, 810));
        assert!(fast.needs_hdr_target());
        assert_eq!(fast.threshold, 2.);
        assert_eq!(fast.strength, 1.5);
        for quality in [
            RenderQuality::Performance,
            RenderQuality::Balanced,
            RenderQuality::Quality,
        ] {
            let post = base.with_quality(quality);
            assert!(post.matches_quality(quality));
            assert!(post.validate().is_ok());
        }
        let direct = PostProcessing {
            bloom: false,
            ..Default::default()
        };
        assert!(!direct.needs_hdr_target());
        assert!(PostProcessing {
            render_scale: f32::NAN,
            ..direct
        }
        .validate()
        .is_err());
        assert!(PostProcessing {
            render_scale: 0.49,
            ..direct
        }
        .validate()
        .is_err());
        assert_eq!(
            PostProcessing {
                render_scale: f32::NAN,
                ..direct
            }
            .target_size(0, -1),
            (1, 1)
        );
    }
}
