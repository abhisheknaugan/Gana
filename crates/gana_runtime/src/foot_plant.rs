use crate::FootContact;

/// World-space thresholds for detecting a planted foot from the uncorrected animation.
#[derive(Clone, Copy, Debug)]
pub struct FootPlantSettings {
    pub enter_speed: f32,
    pub exit_speed: f32,
    pub enter_height: f32,
    pub exit_height: f32,
    pub enter_seconds: f32,
}

#[derive(Clone, Debug)]
pub struct FootPlantDetector {
    settings: FootPlantSettings,
    previous: Option<[f32; 3]>,
    candidate_seconds: f32,
    planted: bool,
}

impl FootPlantDetector {
    pub fn new(settings: FootPlantSettings) -> Result<Self, String> {
        let values = [
            settings.enter_speed,
            settings.exit_speed,
            settings.enter_height,
            settings.exit_height,
            settings.enter_seconds,
        ];
        if values.iter().any(|v| !v.is_finite() || *v < 0.)
            || settings.enter_speed > settings.exit_speed
            || settings.enter_height > settings.exit_height
        {
            return Err("Invalid foot plant thresholds".into());
        }
        Ok(Self {
            settings,
            previous: None,
            candidate_seconds: 0.,
            planted: false,
        })
    }

    pub fn reset(&mut self) {
        self.previous = None;
        self.candidate_seconds = 0.;
        self.planted = false;
    }

    /// Use the animated sole position before IK. A missing contact releases the plant.
    /// The first sample establishes velocity history and cannot plant.
    pub fn update(
        &mut self,
        dt: f32,
        sole: [f32; 3],
        contact: Option<FootContact>,
    ) -> Result<bool, String> {
        if !dt.is_finite() || dt <= 0. || !sole.iter().all(|v| v.is_finite()) {
            return Err("Invalid foot plant sample".into());
        }
        let height = contact
            .map(|c| {
                let norm = c.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !c.position.iter().all(|v| v.is_finite()) || !norm.is_finite() || norm < 1e-7 {
                    return Err("Invalid foot plant contact".to_string());
                }
                let height = (0..3)
                    .map(|i| (sole[i] - c.position[i]) * c.normal[i] / norm)
                    .sum::<f32>()
                    .abs();
                if !height.is_finite() {
                    return Err("Foot plant height overflow".into());
                }
                Ok(height)
            })
            .transpose()?;
        let speed = self
            .previous
            .map(|p| (0..3).map(|i| (sole[i] - p[i]).powi(2)).sum::<f32>().sqrt() / dt);
        if speed.is_some_and(|v| !v.is_finite()) {
            return Err("Foot plant speed overflow".into());
        }
        self.previous = Some(sole);
        if self.planted {
            if speed.is_none_or(|s| s > self.settings.exit_speed)
                || height.is_none_or(|h| h > self.settings.exit_height)
            {
                self.planted = false;
                self.candidate_seconds = 0.;
            }
        } else if speed.is_some_and(|s| s <= self.settings.enter_speed)
            && height.is_some_and(|h| h <= self.settings.enter_height)
        {
            self.candidate_seconds = (self.candidate_seconds + dt).min(self.settings.enter_seconds);
            if self.candidate_seconds >= self.settings.enter_seconds {
                self.planted = true;
            }
        } else {
            self.candidate_seconds = 0.;
        }
        Ok(self.planted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn settings() -> FootPlantSettings {
        FootPlantSettings {
            enter_speed: 0.2,
            exit_speed: 0.8,
            enter_height: 0.03,
            exit_height: 0.08,
            enter_seconds: 0.1,
        }
    }
    #[test]
    fn plant_hysteresis_and_contact_loss() {
        let mut detector = FootPlantDetector::new(settings()).unwrap();
        let ground = Some(FootContact {
            position: [0.; 3],
            normal: [0., 1., 0.],
        });
        assert!(!detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(detector.update(0.05, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.05, [0.02, 0.04, 0.], ground).unwrap());
        detector.reset();
        assert!(!detector.update(0.1, [0.; 3], ground).unwrap());
        assert!(detector.update(0.1, [0.; 3], ground).unwrap());
        assert!(!detector.update(0.1, [0.; 3], None).unwrap());
    }
    #[test]
    fn invalid_plant_samples_do_not_change_history() {
        let mut detector = FootPlantDetector::new(settings()).unwrap();
        detector.update(0.1, [0.; 3], None).unwrap();
        assert!(detector.update(f32::NAN, [1.; 3], None).is_err());
        assert!(detector
            .update(
                0.1,
                [0.; 3],
                Some(FootContact {
                    position: [0.; 3],
                    normal: [0.; 3]
                })
            )
            .is_err());
        assert_eq!(detector.previous, Some([0.; 3]));
        assert!(FootPlantDetector::new(FootPlantSettings {
            exit_speed: 0.1,
            ..settings()
        })
        .is_err());
    }
}
