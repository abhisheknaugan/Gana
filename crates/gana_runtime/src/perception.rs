use std::collections::{HashMap, HashSet};

type V = [f32; 3];
fn valid(v: V) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= 1e9)
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn length(v: V) -> f32 {
    dot(v, v).sqrt()
}

#[derive(Clone, Copy, Debug)]
pub struct SightSettings {
    pub range: f32,
    pub half_angle: f32,
    pub memory_seconds: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct SenseTarget {
    pub id: u64,
    pub position: V,
}
#[derive(Clone, Copy, Debug)]
pub struct SeenTarget {
    pub id: u64,
    pub position: V,
    pub visible: bool,
    pub age: f64,
}

pub struct SightSensor {
    settings: SightSettings,
    memory: HashMap<u64, SeenTarget>,
}
impl SightSensor {
    pub fn new(settings: SightSettings) -> Result<Self, String> {
        if !settings.range.is_finite()
            || !(0. ..=1e6).contains(&settings.range)
            || !settings.half_angle.is_finite()
            || !(0. ..=std::f32::consts::PI).contains(&settings.half_angle)
            || !settings.memory_seconds.is_finite()
            || settings.memory_seconds < 0.
        {
            return Err("Invalid sight settings".into());
        }
        Ok(Self {
            settings,
            memory: HashMap::new(),
        })
    }
    /// The visibility callback can perform a collision ray cast.
    pub fn update(
        &mut self,
        origin: V,
        forward: V,
        elapsed: f64,
        targets: &[SenseTarget],
        mut visible: impl FnMut(V, V) -> bool,
    ) -> Result<(), String> {
        let norm = length(forward);
        if !valid(origin)
            || !valid(forward)
            || !norm.is_finite()
            || norm < 1e-6
            || !elapsed.is_finite()
            || elapsed < 0.
            || targets.len() > 100_000
            || targets.iter().any(|t| t.id == 0 || !valid(t.position))
        {
            return Err("Invalid sight update".into());
        }
        let mut ids = HashSet::new();
        if targets.iter().any(|t| !ids.insert(t.id)) {
            return Err("Duplicate sight target".into());
        }
        let forward = forward.map(|v| v / norm);
        let cosine = self.settings.half_angle.cos();
        for seen in self.memory.values_mut() {
            seen.visible = false;
            seen.age += elapsed;
        }
        self.memory
            .retain(|_, s| s.age <= self.settings.memory_seconds);
        for target in targets {
            let delta = sub(target.position, origin);
            let distance = length(delta);
            if distance > self.settings.range
                || (distance > 1e-6 && dot(delta, forward) / distance < cosine)
                || !visible(origin, target.position)
            {
                continue;
            }
            if self.memory.len() >= 100_000 && !self.memory.contains_key(&target.id) {
                continue;
            }
            self.memory.insert(
                target.id,
                SeenTarget {
                    id: target.id,
                    position: target.position,
                    visible: true,
                    age: 0.,
                },
            );
        }
        self.memory
            .retain(|_, s| s.visible || s.age <= self.settings.memory_seconds);
        Ok(())
    }
    pub fn targets(&self) -> Vec<SeenTarget> {
        let mut targets: Vec<_> = self.memory.values().copied().collect();
        targets.sort_by_key(|t| t.id);
        targets
    }

    pub fn forget(&mut self, id: u64) -> bool {
        self.memory.remove(&id).is_some()
    }

    /// Select the closest visible target, breaking ties by ID.
    pub fn nearest_visible(&self, origin: V) -> Result<Option<SeenTarget>, String> {
        if !valid(origin) {
            return Err("Invalid sight origin".into());
        }
        Ok(self
            .memory
            .values()
            .filter(|t| t.visible)
            .copied()
            .min_by(|a, b| {
                length(sub(a.position, origin))
                    .total_cmp(&length(sub(b.position, origin)))
                    .then(a.id.cmp(&b.id))
            }))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Noise {
    pub position: V,
    pub radius: f32,
}
/// Return audible noises ordered by distance.
pub fn hear(origin: V, sensitivity: f32, noises: &[Noise]) -> Result<Vec<Noise>, String> {
    if !valid(origin)
        || !sensitivity.is_finite()
        || !(0. ..=10.).contains(&sensitivity)
        || noises.len() > 100_000
        || noises
            .iter()
            .any(|n| !valid(n.position) || !n.radius.is_finite() || n.radius < 0.)
    {
        return Err("Invalid hearing query".into());
    }
    let mut audible: Vec<_> = noises
        .iter()
        .copied()
        .filter(|n| length(sub(n.position, origin)) <= n.radius * sensitivity)
        .collect();
    audible.sort_by(|a, b| {
        length(sub(a.position, origin)).total_cmp(&length(sub(b.position, origin)))
    });
    Ok(audible)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_visible_targets_and_forgets_removed_entities() {
        let mut sensor = SightSensor::new(SightSettings {
            range: 10.,
            half_angle: std::f32::consts::PI,
            memory_seconds: 1.,
        })
        .unwrap();
        let targets = [
            SenseTarget {
                id: 2,
                position: [0., 0., 2.],
            },
            SenseTarget {
                id: 1,
                position: [0., 0., 2.],
            },
        ];
        sensor
            .update([0.; 3], [0., 0., 1.], 0., &targets, |_, _| true)
            .unwrap();
        assert_eq!(sensor.nearest_visible([0.; 3]).unwrap().unwrap().id, 1);
        assert!(sensor
            .update(
                [0.; 3],
                [0., 0., 1.],
                0.5,
                &[targets[0], targets[0]],
                |_, _| true
            )
            .is_err());
        assert!(sensor.forget(1));
        assert_eq!(sensor.nearest_visible([0.; 3]).unwrap().unwrap().id, 2);
        sensor
            .update([0.; 3], [0., 0., 1.], 0.1, &[], |_, _| true)
            .unwrap();
        assert!(sensor.nearest_visible([0.; 3]).unwrap().is_none());
    }
    #[test]
    fn sight_respects_cone_occlusion_and_memory() {
        let mut sensor = SightSensor::new(SightSettings {
            range: 10.,
            half_angle: 0.5,
            memory_seconds: 1.,
        })
        .unwrap();
        let targets = [
            SenseTarget {
                id: 1,
                position: [0., 0., 5.],
            },
            SenseTarget {
                id: 2,
                position: [0., 0., -5.],
            },
        ];
        sensor
            .update([0.; 3], [0., 0., 1.], 0., &targets, |_, _| true)
            .unwrap();
        assert_eq!(sensor.targets().len(), 1);
        sensor
            .update([0.; 3], [0., 0., 1.], 0.5, &targets, |_, _| false)
            .unwrap();
        assert!(!sensor.targets()[0].visible);
        sensor
            .update([0.; 3], [0., 0., 1.], 0.6, &[], |_, _| true)
            .unwrap();
        assert!(sensor.targets().is_empty());
    }
}
