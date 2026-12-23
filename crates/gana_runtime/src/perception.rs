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

#[derive(Clone, Copy, Debug)]
pub struct SoundEvent {
    pub source: u64,
    pub position: V,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct HeardTarget {
    pub id: u64,
    pub position: V,
    pub strength: f32,
    pub age: f64,
}

/// Remembers identifiable sounds. The caller supplies attenuation in [0, 1].
pub struct HearingSensor {
    sensitivity: f32,
    memory_seconds: f64,
    memory: HashMap<u64, HeardTarget>,
}

impl HearingSensor {
    pub fn new(sensitivity: f32, memory_seconds: f64) -> Result<Self, String> {
        if !sensitivity.is_finite()
            || !(0. ..=10.).contains(&sensitivity)
            || !memory_seconds.is_finite()
            || memory_seconds < 0.
        {
            return Err("Invalid hearing settings".into());
        }
        Ok(Self {
            sensitivity,
            memory_seconds,
            memory: HashMap::new(),
        })
    }

    pub fn update(
        &mut self,
        origin: V,
        elapsed: f64,
        sounds: &[SoundEvent],
        mut attenuation: impl FnMut(V, V) -> f32,
    ) -> Result<(), String> {
        if !valid(origin)
            || !elapsed.is_finite()
            || elapsed < 0.
            || sounds.len() > 100_000
            || sounds.iter().any(|s| {
                s.source == 0 || !valid(s.position) || !s.radius.is_finite() || s.radius < 0.
            })
        {
            return Err("Invalid hearing update".into());
        }
        let mut ids = HashSet::new();
        if sounds.iter().any(|s| !ids.insert(s.source)) {
            return Err("Duplicate sound source".into());
        }
        let mut heard = Vec::new();
        for sound in sounds {
            let max_radius = f64::from(sound.radius) * f64::from(self.sensitivity);
            let distance = f64::from(length(sub(sound.position, origin)));
            if self.sensitivity == 0. || distance > max_radius {
                continue;
            }
            let factor = attenuation(origin, sound.position);
            if !factor.is_finite() || !(0. ..=1.).contains(&factor) {
                return Err("Invalid sound attenuation".into());
            }
            let radius = max_radius * f64::from(factor);
            if factor > 0. && distance <= radius {
                let strength = if radius == 0. {
                    1.
                } else {
                    (1. - distance / radius) as f32
                };
                heard.push(HeardTarget {
                    id: sound.source,
                    position: sound.position,
                    strength,
                    age: 0.,
                });
            }
        }
        for target in self.memory.values_mut() {
            target.age += elapsed;
        }
        self.memory.retain(|_, t| t.age <= self.memory_seconds);
        heard.sort_by(|a, b| b.strength.total_cmp(&a.strength).then(a.id.cmp(&b.id)));
        for target in heard {
            if self.memory.len() < 100_000 || self.memory.contains_key(&target.id) {
                self.memory.insert(target.id, target);
            }
        }
        Ok(())
    }

    /// Strongest first, then newest, then lowest source ID.
    pub fn targets(&self) -> Vec<HeardTarget> {
        let mut targets: Vec<_> = self.memory.values().copied().collect();
        targets.sort_by(|a, b| {
            b.strength
                .total_cmp(&a.strength)
                .then(a.age.total_cmp(&b.age))
                .then(a.id.cmp(&b.id))
        });
        targets
    }

    pub fn forget(&mut self, id: u64) -> bool {
        self.memory.remove(&id).is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactEvidence {
    Sight,
    Hearing,
}

#[derive(Clone, Copy, Debug)]
pub struct PerceptionContact {
    pub id: u64,
    pub position: V,
    pub evidence: ContactEvidence,
    pub visible: bool,
    pub age: f64,
    pub confidence: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ContactQuery {
    pub visible_only: bool,
    pub evidence: Option<ContactEvidence>,
    pub min_confidence: f64,
    pub max_age: Option<f64>,
}

impl ContactQuery {
    pub fn validate(self) -> Result<(), String> {
        if !self.min_confidence.is_finite()
            || !(0. ..=1.).contains(&self.min_confidence)
            || self.max_age.is_some_and(|age| !age.is_finite() || age < 0.)
        {
            return Err("Invalid perception query".into());
        }
        Ok(())
    }

    fn matches(self, c: PerceptionContact) -> bool {
        (!self.visible_only || c.visible)
            && self.evidence.is_none_or(|e| e == c.evidence)
            && c.confidence >= self.min_confidence
            && self.max_age.is_none_or(|age| c.age <= age)
    }
}

/// An immutable, ranked perception snapshot for a simulation tick.
#[derive(Clone, Debug)]
pub struct PerceptionSnapshot {
    contacts: Vec<PerceptionContact>,
}

impl PerceptionSnapshot {
    pub fn new(sight: &SightSensor, hearing: &HearingSensor) -> Self {
        Self {
            contacts: perceived_contacts(sight, hearing),
        }
    }

    pub fn contacts(&self) -> &[PerceptionContact] {
        &self.contacts
    }

    pub fn best(&self, query: ContactQuery) -> Result<Option<PerceptionContact>, String> {
        query.validate()?;
        Ok(self.contacts.iter().copied().find(|&c| query.matches(c)))
    }
}

/// Retains a qualifying target until a better contact exceeds the switch margin.
pub struct ContactTracker {
    query: ContactQuery,
    switch_margin: f64,
    selected: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct ContactSelection {
    pub previous: Option<u64>,
    pub current: Option<PerceptionContact>,
}

impl ContactTracker {
    pub fn new(query: ContactQuery, switch_margin: f64) -> Result<Self, String> {
        query.validate()?;
        if !switch_margin.is_finite() || !(0. ..=1.).contains(&switch_margin) {
            return Err("Invalid contact switch margin".into());
        }
        Ok(Self {
            query,
            switch_margin,
            selected: None,
        })
    }

    pub fn update(&mut self, snapshot: &PerceptionSnapshot) -> ContactSelection {
        let previous = self.selected;
        let best = snapshot
            .contacts
            .iter()
            .copied()
            .find(|&c| self.query.matches(c));
        let retained = snapshot
            .contacts
            .iter()
            .copied()
            .find(|&c| Some(c.id) == previous && self.query.matches(c));
        let current = match (retained, best) {
            (Some(old), Some(new))
                if old.visible == new.visible
                    && new.confidence <= old.confidence + self.switch_margin =>
            {
                Some(old)
            }
            (_, best) => best,
        };
        self.selected = current.map(|c| c.id);
        ContactSelection { previous, current }
    }

    pub fn clear(&mut self) {
        self.selected = None;
    }
}

/// Fuse sensor memories by source ID. Visible contacts rank first, followed by
/// strength discounted by age. A contact's position comes from its best evidence.
pub fn perceived_contacts(sight: &SightSensor, hearing: &HearingSensor) -> Vec<PerceptionContact> {
    fn compare(a: &PerceptionContact, b: &PerceptionContact) -> std::cmp::Ordering {
        b.visible
            .cmp(&a.visible)
            .then(b.confidence.total_cmp(&a.confidence))
            .then(a.age.total_cmp(&b.age))
            .then(a.id.cmp(&b.id))
            .then(
                (a.evidence == ContactEvidence::Hearing)
                    .cmp(&(b.evidence == ContactEvidence::Hearing)),
            )
    }
    let mut contacts = HashMap::<u64, PerceptionContact>::new();
    let mut insert = |contact: PerceptionContact| {
        let current = contacts.entry(contact.id).or_insert(contact);
        if compare(&contact, current).is_lt() {
            *current = contact;
        }
    };
    for target in sight.memory.values() {
        insert(PerceptionContact {
            id: target.id,
            position: target.position,
            evidence: ContactEvidence::Sight,
            visible: target.visible,
            age: target.age,
            confidence: 1. / (1. + target.age),
        });
    }
    for target in hearing.memory.values() {
        insert(PerceptionContact {
            id: target.id,
            position: target.position,
            evidence: ContactEvidence::Hearing,
            visible: false,
            age: target.age,
            confidence: f64::from(target.strength) / (1. + target.age),
        });
    }
    let mut result: Vec<_> = contacts.into_values().collect();
    result.sort_by(compare);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_tracker_resists_small_changes_and_drops_missing_targets() {
        fn contact(id: u64, confidence: f64, visible: bool) -> PerceptionContact {
            PerceptionContact {
                id,
                confidence,
                visible,
                position: [0.; 3],
                age: 0.,
                evidence: if visible {
                    ContactEvidence::Sight
                } else {
                    ContactEvidence::Hearing
                },
            }
        }
        let mut tracker = ContactTracker::new(ContactQuery::default(), 0.1).unwrap();
        assert!(ContactTracker::new(ContactQuery::default(), f64::NAN).is_err());
        let snapshot = |contacts| PerceptionSnapshot { contacts };
        let first = tracker.update(&snapshot(vec![contact(1, 0.7, false)]));
        assert_eq!(first.previous, None);
        let close = tracker.update(&snapshot(vec![
            contact(2, 0.75, false),
            contact(1, 0.7, false),
        ]));
        assert_eq!(close.current.unwrap().id, 1);
        let strong = tracker.update(&snapshot(vec![
            contact(2, 0.9, false),
            contact(1, 0.7, false),
        ]));
        assert_eq!(strong.current.unwrap().id, 2);
        let visible = tracker.update(&snapshot(vec![
            contact(3, 0.2, true),
            contact(2, 0.9, false),
        ]));
        assert_eq!(visible.current.unwrap().id, 3);
        let gone = tracker.update(&snapshot(vec![]));
        assert_eq!(gone.previous, Some(3));
        assert!(gone.current.is_none());
    }

    #[test]
    fn fused_contacts_prefer_visible_and_deduplicate_sources() {
        let mut sight = SightSensor::new(SightSettings {
            range: 10.,
            half_angle: 1.,
            memory_seconds: 2.,
        })
        .unwrap();
        let mut hearing = HearingSensor::new(1., 2.).unwrap();
        sight
            .update(
                [0.; 3],
                [0., 0., 1.],
                0.,
                &[SenseTarget {
                    id: 2,
                    position: [0., 0., 5.],
                }],
                |_, _| true,
            )
            .unwrap();
        hearing
            .update(
                [0.; 3],
                0.,
                &[
                    SoundEvent {
                        source: 1,
                        position: [0., 0., 1.],
                        radius: 10.,
                    },
                    SoundEvent {
                        source: 2,
                        position: [0., 0., 1.],
                        radius: 10.,
                    },
                ],
                |_, _| 1.,
            )
            .unwrap();
        let contacts = perceived_contacts(&sight, &hearing);
        assert_eq!(contacts.len(), 2);
        assert_eq!(
            (contacts[0].id, contacts[0].evidence),
            (2, ContactEvidence::Sight)
        );
        assert_eq!(contacts[1].id, 1);
        sight
            .update([0.; 3], [0., 0., 1.], 1., &[], |_, _| true)
            .unwrap();
        let contacts = perceived_contacts(&sight, &hearing);
        assert_eq!(contacts[1].id, 2);
        assert_eq!(contacts[1].evidence, ContactEvidence::Hearing);
    }

    #[test]
    fn snapshot_queries_filter_without_changing_sensor_memory() {
        let sight = SightSensor::new(SightSettings {
            range: 10.,
            half_angle: 1.,
            memory_seconds: 2.,
        })
        .unwrap();
        let mut hearing = HearingSensor::new(1., 2.).unwrap();
        hearing
            .update(
                [0.; 3],
                0.,
                &[SoundEvent {
                    source: 4,
                    position: [0., 0., 2.],
                    radius: 10.,
                }],
                |_, _| 1.,
            )
            .unwrap();
        let snapshot = PerceptionSnapshot::new(&sight, &hearing);
        assert_eq!(
            snapshot.best(ContactQuery::default()).unwrap().unwrap().id,
            4
        );
        assert!(snapshot
            .best(ContactQuery {
                visible_only: true,
                ..Default::default()
            })
            .unwrap()
            .is_none());
        assert!(snapshot
            .best(ContactQuery {
                min_confidence: f64::NAN,
                ..Default::default()
            })
            .is_err());
        hearing.update([0.; 3], 3., &[], |_, _| 1.).unwrap();
        assert_eq!(snapshot.contacts().len(), 1);
    }

    #[test]
    fn hearing_ranks_remembers_and_validates_atomically() {
        let mut sensor = HearingSensor::new(1., 1.).unwrap();
        let sounds = [
            SoundEvent {
                source: 2,
                position: [0., 0., 2.],
                radius: 10.,
            },
            SoundEvent {
                source: 1,
                position: [0., 0., 2.],
                radius: 10.,
            },
            SoundEvent {
                source: 3,
                position: [0., 0., 8.],
                radius: 10.,
            },
        ];
        sensor.update([0.; 3], 0., &sounds, |_, _| 1.).unwrap();
        assert_eq!(
            sensor.targets().iter().map(|t| t.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert!(sensor
            .update([0.; 3], 0.5, &sounds, |_, _| f32::NAN)
            .is_err());
        assert_eq!(sensor.targets()[0].age, 0.);
        sensor.update([0.; 3], 0.5, &[], |_, _| 1.).unwrap();
        assert_eq!(sensor.targets()[0].age, 0.5);
        assert!(sensor.forget(2));
        sensor.update([0.; 3], 0.6, &[], |_, _| 1.).unwrap();
        assert!(sensor.targets().is_empty());
        sensor.update([0.; 3], 0., &sounds, |_, _| 0.1).unwrap();
        assert!(sensor.targets().is_empty());
    }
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
