//! Authored bounds and capture settings for a local reflection probe.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneReflectionProbe {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub face_size: u32,
    pub clip: [f32; 2],
}

impl Default for SceneReflectionProbe {
    fn default() -> Self {
        Self {
            center: [0., 2., 0.],
            half_extents: [10., 5., 10.],
            face_size: 128,
            clip: [0.1, 100.],
        }
    }
}

impl SceneReflectionProbe {
    pub fn validate(self) -> Result<(), String> {
        if !self.center.iter().all(|v| v.is_finite())
            || !self.half_extents.iter().all(|v| v.is_finite() && *v > 0.)
            || !(16..=2048).contains(&self.face_size)
            || !self.clip.iter().all(|v| v.is_finite())
            || self.clip[0] <= 0.
            || self.clip[1] <= self.clip[0]
        {
            return Err("Invalid scene reflection probe".into());
        }
        Ok(())
    }

    /// Position, half extents, near and far clip, then face resolution.
    pub fn values(self) -> [f32; 9] {
        let [x, y, z] = self.center;
        let [a, b, c] = self.half_extents;
        [
            x,
            y,
            z,
            a,
            b,
            c,
            self.clip[0],
            self.clip[1],
            self.face_size as f32,
        ]
    }

    pub fn from_values(v: [f32; 9]) -> Result<Self, String> {
        if !v[8].is_finite() || v[8].fract() != 0. || !(16.0..=2048.0).contains(&v[8]) {
            return Err("Probe face resolution must be an integer from 16 to 2048".into());
        }
        let probe = Self {
            center: [v[0], v[1], v[2]],
            half_extents: [v[3], v[4], v[5]],
            clip: [v[6], v[7]],
            face_size: v[8] as u32,
        };
        probe.validate()?;
        Ok(probe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_settings_and_round_trips_scene() {
        let probe = SceneReflectionProbe::default();
        assert_eq!(
            SceneReflectionProbe::from_values(probe.values()).unwrap(),
            probe
        );
        let scene = crate::Scene {
            reflection_probe: Some(probe),
            ..Default::default()
        };
        let encoded = crate::scene_io::encode(&scene).unwrap();
        assert!(encoded.starts_with("gana-scene 68\n"));
        assert_eq!(
            crate::scene_io::decode(&encoded).unwrap().reflection_probe,
            Some(probe)
        );
        let record = encoded
            .lines()
            .find(|l| l.starts_with("scene-reflection-probe "))
            .unwrap();
        assert!(crate::scene_io::decode(&format!("{encoded}{record}\n")).is_err());
        assert!(crate::scene_io::decode(&encoded.replace(record, "")).is_err());
        assert!(SceneReflectionProbe {
            half_extents: [0., 1., 1.],
            ..probe
        }
        .validate()
        .is_err());
        let mut values = probe.values();
        values[8] = 32.5;
        assert!(SceneReflectionProbe::from_values(values).is_err());
        values[8] = 128.;
        values[0] = f32::NAN;
        assert!(SceneReflectionProbe::from_values(values).is_err());
    }

    #[test]
    fn weather_and_probe_round_trip_together() {
        let scene = crate::Scene {
            reflection_probe: Some(SceneReflectionProbe::default()),
            weather: Some(
                crate::WeatherTimeline::new(vec![crate::WeatherKey {
                    hour: 12.,
                    weather: Default::default(),
                }])
                .unwrap(),
            ),
            ..Default::default()
        };
        let decoded = crate::scene_io::decode(&crate::scene_io::encode(&scene).unwrap()).unwrap();
        assert_eq!(decoded.reflection_probe, scene.reflection_probe);
        assert_eq!(decoded.weather, scene.weather);
    }
}
