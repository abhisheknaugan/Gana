use gana_core::{FacialExpression, MorphAnimation, MorphTarget};
use std::collections::{HashMap, HashSet};

struct FaceFade {
    source: Vec<f32>,
    elapsed: f64,
    duration: f64,
}

/// Named morph playback with optional expression overrides.
pub struct FacialAnimator {
    targets: HashMap<String, usize>,
    clips: Vec<MorphAnimation>,
    clip_names: HashMap<String, usize>,
    active: Option<usize>,
    time: f64,
    looping: bool,
    fade: Option<FaceFade>,
    overrides: HashMap<usize, f32>,
    rest: Vec<f32>,
}

impl FacialAnimator {
    pub fn new(targets: &[MorphTarget], clips: Vec<MorphAnimation>) -> Result<Self, String> {
        if targets.is_empty()
            || targets.len() > 128
            || clips.iter().any(|c| c.weight_count() != targets.len())
        {
            return Err("Invalid facial target or clip dimensions".into());
        }
        let mut seen = HashSet::new();
        if targets
            .iter()
            .any(|t| t.name.is_empty() || !seen.insert(t.name.as_str()))
        {
            return Err("Invalid or duplicate facial target name".into());
        }
        seen.clear();
        if clips
            .iter()
            .any(|c| c.name.is_empty() || !seen.insert(c.name.as_str()))
        {
            return Err("Invalid or duplicate facial clip name".into());
        }
        Ok(Self {
            targets: targets
                .iter()
                .enumerate()
                .map(|(i, t)| (t.name.clone(), i))
                .collect(),
            clip_names: clips
                .iter()
                .enumerate()
                .map(|(i, c)| (c.name.clone(), i))
                .collect(),
            clips,
            active: None,
            time: 0.,
            looping: true,
            fade: None,
            overrides: HashMap::new(),
            rest: vec![0.; targets.len()],
        })
    }

    /// Set the mesh's authored default weights, used when no clip is playing.
    pub fn set_rest_weights(&mut self, weights: &[f32]) -> Result<(), String> {
        if weights.len() != self.targets.len() || weights.iter().any(|v| !v.is_finite()) {
            return Err("Invalid facial rest weights".into());
        }
        self.rest.copy_from_slice(weights);
        Ok(())
    }

    /// Return to the authored default weights, optionally fading from the current pose.
    pub fn stop(&mut self, fade_seconds: f64) -> Result<(), String> {
        if !fade_seconds.is_finite() || fade_seconds < 0. {
            return Err("Invalid facial fade duration".into());
        }
        let fade = if fade_seconds > 0. {
            Some(FaceFade {
                source: self.base_weights()?,
                elapsed: 0.,
                duration: fade_seconds,
            })
        } else {
            None
        };
        self.active = None;
        self.time = 0.;
        self.fade = fade;
        Ok(())
    }

    /// Start a clip. A fade blends from the currently evaluated animation pose.
    pub fn play(&mut self, name: &str, looping: bool, fade_seconds: f64) -> Result<(), String> {
        if !fade_seconds.is_finite() || fade_seconds < 0. {
            return Err("Invalid facial fade duration".into());
        }
        let index = *self.clip_names.get(name).ok_or("Unknown facial clip")?;
        let fade = if fade_seconds > 0. {
            Some(FaceFade {
                source: self.base_weights()?,
                elapsed: 0.,
                duration: fade_seconds,
            })
        } else {
            None
        };
        self.active = Some(index);
        self.time = 0.;
        self.looping = looping;
        self.fade = fade;
        Ok(())
    }

    pub fn advance(&mut self, elapsed: f64) -> Result<(), String> {
        if !elapsed.is_finite() || elapsed < 0. || !(self.time + elapsed).is_finite() {
            return Err("Invalid facial playback delta".into());
        }
        if let Some(index) = self.active {
            let duration = f64::from(self.clips[index].duration());
            let next = self.time + elapsed;
            self.time = if duration <= 0. {
                0.
            } else if self.looping {
                next.rem_euclid(duration)
            } else {
                next.min(duration)
            };
        }
        if let Some(fade) = &mut self.fade {
            fade.elapsed = (fade.elapsed + elapsed).min(fade.duration);
            if fade.elapsed >= fade.duration {
                self.fade = None;
            }
        }
        Ok(())
    }

    /// Scrub the active clip. Seeking cancels an in-progress fade and preserves overrides.
    pub fn seek(&mut self, time: f64) -> Result<(), String> {
        if !time.is_finite() || time < 0. {
            return Err("Invalid facial seek time".into());
        }
        let index = self.active.ok_or("No active facial clip")?;
        let duration = f64::from(self.clips[index].duration());
        self.time = if duration <= 0. {
            0.
        } else if self.looping {
            time.rem_euclid(duration)
        } else {
            time.min(duration)
        };
        self.fade = None;
        Ok(())
    }

    pub fn time(&self) -> f64 {
        self.time
    }

    /// Override one target after animation blending. Weights may exceed the unit interval.
    pub fn set_override(&mut self, name: &str, weight: f32) -> Result<(), String> {
        if !weight.is_finite() {
            return Err("Invalid facial weight".into());
        }
        let index = *self.targets.get(name).ok_or("Unknown facial target")?;
        self.overrides.insert(index, weight);
        Ok(())
    }

    pub fn clear_overrides(&mut self) {
        self.overrides.clear();
    }

    /// Replace overrides only after every named target has been resolved.
    pub fn set_expression(&mut self, expression: &FacialExpression) -> Result<(), String> {
        let overrides = expression
            .weights()
            .iter()
            .map(|(name, &weight)| {
                self.targets
                    .get(name)
                    .copied()
                    .map(|index| (index, weight))
                    .ok_or_else(|| format!("Unknown facial target {name}"))
            })
            .collect::<Result<HashMap<_, _>, _>>()?;
        self.overrides = overrides;
        Ok(())
    }

    pub fn expression(&self) -> Result<FacialExpression, String> {
        FacialExpression::new(self.targets.iter().filter_map(|(name, index)| {
            self.overrides
                .get(index)
                .map(|&weight| (name.clone(), weight))
        }))
    }

    fn base_weights(&self) -> Result<Vec<f32>, String> {
        let mut weights = match self.active {
            Some(index) => self.clips[index].sample(self.time as f32)?,
            None => self.rest.clone(),
        };
        if let Some(fade) = &self.fade {
            let t = (fade.elapsed / fade.duration) as f32;
            for (weight, source) in weights.iter_mut().zip(&fade.source) {
                *weight = *source * (1. - t) + *weight * t;
            }
        }
        if weights.iter().any(|v| !v.is_finite()) {
            return Err("Facial blend overflow".into());
        }
        Ok(weights)
    }

    pub fn weights(&self) -> Result<Vec<f32>, String> {
        let mut weights = self.base_weights()?;
        for (&index, &weight) in &self.overrides {
            weights[index] = weight;
        }
        Ok(weights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{Interpolation, MorphKey};

    fn targets() -> Vec<MorphTarget> {
        ["smile", "blink"]
            .iter()
            .map(|name| MorphTarget::new((*name).into(), 1, vec![]).unwrap())
            .collect()
    }

    #[test]
    fn expression_replacement_is_atomic_and_preserves_base_animation() {
        let mut face = FacialAnimator::new(&targets(), vec![clip("smile", [1., 0.])]).unwrap();
        face.play("smile", false, 0.).unwrap();
        face.seek(0.5).unwrap();
        face.set_override("blink", 0.8).unwrap();
        let invalid = FacialExpression::new([("unknown".into(), 1.)]).unwrap();
        assert!(face.set_expression(&invalid).is_err());
        assert_eq!(face.expression().unwrap().weights()["blink"], 0.8);
        let expression = FacialExpression::new([("smile".into(), 0.2)]).unwrap();
        face.set_expression(&expression).unwrap();
        assert_eq!(face.weights().unwrap(), vec![0.2, 0.]);
        face.clear_overrides();
        assert_eq!(face.weights().unwrap(), vec![0.5, 0.]);
    }
    fn clip(name: &str, end: [f32; 2]) -> MorphAnimation {
        let key = |time, values: [f32; 2]| MorphKey {
            time,
            values: values.to_vec(),
            incoming: vec![0.; 2],
            outgoing: vec![0.; 2],
        };
        MorphAnimation::new(
            name.into(),
            Interpolation::Linear,
            vec![key(0., [0.; 2]), key(1., end)],
            2,
        )
        .unwrap()
    }

    #[test]
    fn facial_playback_fades_loops_and_overrides_named_weights() {
        let mut face = FacialAnimator::new(
            &targets(),
            vec![clip("smile", [1., 0.]), clip("blink", [0., 1.])],
        )
        .unwrap();
        face.play("smile", false, 0.).unwrap();
        face.advance(1.).unwrap();
        assert_eq!(face.weights().unwrap(), [1., 0.]);
        face.play("blink", true, 1.).unwrap();
        face.advance(0.5).unwrap();
        assert_eq!(face.weights().unwrap(), [0.5, 0.25]);
        face.set_override("blink", 2.).unwrap();
        assert_eq!(face.weights().unwrap(), [0.5, 2.]);
        face.clear_overrides();
        face.advance(0.5).unwrap();
        assert_eq!(face.weights().unwrap(), [0., 0.]);
        assert!(face.set_override("missing", 1.).is_err());
        assert!(face.advance(f64::NAN).is_err());
    }

    #[test]
    fn stopping_fades_to_imported_rest_weights() {
        let mut face = FacialAnimator::new(&targets(), vec![clip("smile", [1., 0.])]).unwrap();
        face.set_rest_weights(&[0.2, 0.4]).unwrap();
        assert_eq!(face.weights().unwrap(), [0.2, 0.4]);
        face.play("smile", false, 0.).unwrap();
        face.advance(1.).unwrap();
        face.stop(1.).unwrap();
        face.advance(0.5).unwrap();
        let weights = face.weights().unwrap();
        assert!((weights[0] - 0.6).abs() < 1e-6 && (weights[1] - 0.2).abs() < 1e-6);
        face.advance(0.5).unwrap();
        assert_eq!(face.weights().unwrap(), [0.2, 0.4]);
        assert!(face.set_rest_weights(&[f32::NAN, 0.]).is_err());
        assert!(face.set_rest_weights(&[]).is_err());
        assert_eq!(face.weights().unwrap(), [0.2, 0.4]);
    }
    #[test]
    fn facial_scrubbing_wraps_or_clamps_and_cancels_fades() {
        let mut face = FacialAnimator::new(&targets(), vec![clip("smile", [1., 0.])]).unwrap();
        assert!(face.seek(0.).is_err());
        face.play("smile", true, 1.).unwrap();
        face.set_override("blink", 0.7).unwrap();
        face.seek(1.25).unwrap();
        assert_eq!(face.time(), 0.25);
        assert_eq!(face.weights().unwrap(), [0.25, 0.7]);
        assert!(face.seek(f64::INFINITY).is_err());
        assert_eq!(face.time(), 0.25);
        face.play("smile", false, 0.).unwrap();
        face.seek(10.).unwrap();
        assert_eq!(face.time(), 1.);
    }

    #[test]
    fn interrupted_fades_keep_continuity_and_invalid_rigs_are_rejected() {
        let targets = targets();
        assert!(FacialAnimator::new(
            &targets,
            vec![clip("same", [1., 0.]), clip("same", [0., 1.])]
        )
        .is_err());
        assert!(FacialAnimator::new(&targets[..1], vec![clip("smile", [1., 0.])]).is_err());
        let mut duplicate = targets.clone();
        duplicate[1].name = duplicate[0].name.clone();
        assert!(FacialAnimator::new(&duplicate, vec![]).is_err());
        let mut face = FacialAnimator::new(
            &targets,
            vec![clip("smile", [1., 0.]), clip("blink", [0., 1.])],
        )
        .unwrap();
        face.play("smile", false, 0.).unwrap();
        face.advance(1.).unwrap();
        face.play("blink", false, 1.).unwrap();
        face.advance(0.5).unwrap();
        let before = face.weights().unwrap();
        face.play("smile", false, 1.).unwrap();
        assert_eq!(face.weights().unwrap(), before);
        assert!(face.play("missing", false, 0.).is_err());
        assert_eq!(face.weights().unwrap(), before);
    }
}
