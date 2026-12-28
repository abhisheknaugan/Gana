#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub wind: [f32; 3],
    pub cloud: f32,
    pub rain: f32,
    pub snow: f32,
    pub wetness: f32,
    /// Meteorological visibility in metres.
    pub visibility: f32,
}
impl Default for Weather {
    fn default() -> Self {
        Self {
            wind: [0.; 3],
            cloud: 0.1,
            rain: 0.,
            snow: 0.,
            wetness: 0.,
            visibility: 20_000.,
        }
    }
}
impl Weather {
    /// Apply atmospheric extinction and cloud cover to the scene lighting.
    pub fn apply_lighting(self, mut light: crate::SceneLighting) -> crate::SceneLighting {
        light.cloud_coverage = self.cloud;
        light.fog.density = light
            .fog
            .density
            .max((3.912 / self.visibility) - 3.912 / 20_000.)
            .clamp(0., 1.);
        light
    }
    pub fn validate(self) -> bool {
        self.wind.iter().all(|v| v.is_finite() && v.abs() <= 200.)
            && [self.cloud, self.rain, self.snow, self.wetness]
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
            && self.visibility.is_finite()
            && (1. ..=1e7).contains(&self.visibility)
            && self.rain + self.snow <= 1.00001
    }
    fn blend(self, b: Self, t: f32) -> Self {
        let mix = |x, y| x * (1. - t) + y * t;
        Self {
            wind: std::array::from_fn(|i| mix(self.wind[i], b.wind[i])),
            cloud: mix(self.cloud, b.cloud),
            rain: mix(self.rain, b.rain),
            snow: mix(self.snow, b.snow),
            wetness: mix(self.wetness, b.wetness),
            visibility: mix(self.visibility, b.visibility),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherKey {
    pub hour: f32,
    pub weather: Weather,
}

/// A cyclic 24-hour weather schedule with smooth transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherTimeline {
    keys: Vec<WeatherKey>,
}

impl WeatherTimeline {
    pub fn new(mut keys: Vec<WeatherKey>) -> Result<Self, String> {
        if keys.is_empty()
            || keys.len() > 1024
            || keys.iter().any(|k| {
                !k.hour.is_finite() || !(0. ..24.).contains(&k.hour) || !k.weather.validate()
            })
        {
            return Err("Invalid weather timeline".into());
        }
        keys.sort_by(|a, b| a.hour.total_cmp(&b.hour));
        if keys.windows(2).any(|w| w[0].hour == w[1].hour) {
            return Err("Duplicate weather hour".into());
        }
        Ok(Self { keys })
    }
    pub fn keys(&self) -> &[WeatherKey] {
        &self.keys
    }
    pub fn sample(&self, hour: f64) -> Result<Weather, String> {
        if !hour.is_finite() {
            return Err("Invalid time of day".into());
        }
        if self.keys.len() == 1 {
            return Ok(self.keys[0].weather);
        }
        let h = hour.rem_euclid(24.) as f32;
        let upper = self.keys.partition_point(|k| k.hour <= h);
        let a = self.keys[(upper + self.keys.len() - 1) % self.keys.len()];
        let b = self.keys[upper % self.keys.len()];
        let span = (b.hour - a.hour).rem_euclid(24.);
        let t = ((h - a.hour).rem_euclid(24.) / span).clamp(0., 1.);
        Ok(a.weather.blend(b.weather, t * t * (3. - 2. * t)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_round_trip_and_streaming_preserve_transitions() {
        let clear = WeatherKey {
            hour: 6.,
            weather: Weather::default(),
        };
        let storm = WeatherKey {
            hour: 18.,
            weather: Weather {
                cloud: 0.95,
                rain: 0.8,
                wetness: 0.9,
                visibility: 500.,
                wind: [12., 0., 2.],
                ..Weather::default()
            },
        };
        let timeline = WeatherTimeline::new(vec![storm, clear]).unwrap();
        let scene = crate::Scene {
            weather: Some(timeline.clone()),
            ..Default::default()
        };
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 67"));
        let restored = crate::scene_io::decode(&encoded).unwrap();
        assert_eq!(restored.weather, scene.weather);
        let split = crate::WorldSceneCells::split(&restored, 1000.).unwrap();
        assert_eq!(split.global.weather, scene.weather);
        let midday = timeline.sample(12.).unwrap();
        assert!((midday.wetness - 0.45).abs() < 1e-5);
        assert_eq!(timeline.sample(0.).unwrap(), timeline.sample(24.).unwrap());
        assert!(restored.lighting_at_hour(12.).unwrap().fog.density > 0.);
        assert!(WeatherTimeline::new(vec![clear, clear]).is_err());
        assert!(WeatherTimeline::new(vec![WeatherKey {
            hour: f32::NAN,
            ..clear
        }])
        .is_err());
    }
}
