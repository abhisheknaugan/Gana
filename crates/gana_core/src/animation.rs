use crate::{JointPose, Rotation, Skeleton};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackProperty {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    Linear,
    Cubic,
}

/// Cubic tangents are derivatives per second, in the same component order as the value.
/// Rotation values and tangents use xyzw order. Translation and scale use xyz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub time: f32,
    pub value: [f32; 4],
    pub incoming: [f32; 4],
    pub outgoing: [f32; 4],
}

impl Keyframe {
    pub fn new(time: f32, value: [f32; 4]) -> Self {
        Self {
            time,
            value,
            incoming: [0.; 4],
            outgoing: [0.; 4],
        }
    }
}

#[derive(Clone, Debug)]
pub struct AnimationTrack {
    joint: usize,
    property: TrackProperty,
    interpolation: Interpolation,
    keys: Vec<Keyframe>,
}

impl AnimationTrack {
    pub fn new(
        joint: usize,
        property: TrackProperty,
        interpolation: Interpolation,
        mut keys: Vec<Keyframe>,
    ) -> Result<Self, String> {
        if keys.is_empty() || keys.len() > 1_000_000 {
            return Err("Invalid animation key count".into());
        }
        for i in 0..keys.len() {
            let k = &mut keys[i];
            if !k.time.is_finite()
                || k.time < 0.
                || !k
                    .value
                    .iter()
                    .chain(&k.incoming)
                    .chain(&k.outgoing)
                    .all(|v| v.is_finite())
            {
                return Err("Non-finite animation key".into());
            }
            if property == TrackProperty::Rotation {
                k.value = Rotation::from_xyzw(k.value)?.xyzw();
            }
            if i > 0 && keys[i - 1].time >= keys[i].time {
                return Err("Animation key times must increase".into());
            }
        }
        Ok(Self {
            joint,
            property,
            interpolation,
            keys,
        })
    }
    pub fn joint(&self) -> usize {
        self.joint
    }
    pub fn property(&self) -> TrackProperty {
        self.property
    }
    pub fn keys(&self) -> &[Keyframe] {
        &self.keys
    }
    pub fn interpolation(&self) -> Interpolation {
        self.interpolation
    }

    fn sample(&self, time: f32) -> Result<[f32; 4], String> {
        let upper = self.keys.partition_point(|k| k.time <= time);
        if upper == 0 {
            return Ok(self.keys[0].value);
        }
        if upper == self.keys.len() || self.interpolation == Interpolation::Step {
            return Ok(self.keys[upper - 1].value);
        }
        let a = self.keys[upper - 1];
        let b = self.keys[upper];
        let dt = b.time - a.time;
        let t = (time - a.time) / dt;
        let value = match self.interpolation {
            Interpolation::Step => a.value,
            Interpolation::Linear if self.property == TrackProperty::Rotation => {
                Rotation::from_xyzw(a.value)?
                    .slerp(Rotation::from_xyzw(b.value)?, t)
                    .xyzw()
            }
            Interpolation::Linear => {
                std::array::from_fn(|i| a.value[i] * (1. - t) + b.value[i] * t)
            }
            Interpolation::Cubic => {
                let t2 = t * t;
                let t3 = t2 * t;
                std::array::from_fn(|i| {
                    (2. * t3 - 3. * t2 + 1.) * a.value[i]
                        + (t3 - 2. * t2 + t) * dt * a.outgoing[i]
                        + (-2. * t3 + 3. * t2) * b.value[i]
                        + (t3 - t2) * dt * b.incoming[i]
                })
            }
        };
        if !value.iter().all(|v| v.is_finite()) {
            return Err("Animation sample overflow".into());
        }
        if self.property == TrackProperty::Rotation {
            Ok(Rotation::from_xyzw(value)?.xyzw())
        } else {
            Ok(value)
        }
    }
}

#[derive(Clone, Debug)]
pub struct AnimationClip {
    pub name: String,
    tracks: Vec<AnimationTrack>,
    duration: f32,
    joint_count: usize,
    events: Vec<AnimationEvent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationEvent {
    pub time: f32,
    pub name: String,
}

impl AnimationClip {
    pub fn new(
        name: String,
        joint_count: usize,
        tracks: Vec<AnimationTrack>,
    ) -> Result<Self, String> {
        if joint_count == 0
            || joint_count > 4096
            || tracks.is_empty()
            || tracks.len() > joint_count * 3
        {
            return Err("Invalid animation track count".into());
        }
        let mut channels = HashSet::new();
        let mut duration: f32 = 0.;
        for track in &tracks {
            if track.joint >= joint_count || !channels.insert((track.joint, track.property)) {
                return Err("Invalid or duplicate animation channel".into());
            }
            duration = duration.max(track.keys.last().unwrap().time);
        }
        Ok(Self {
            name,
            tracks,
            duration,
            joint_count,
            events: Vec::new(),
        })
    }
    /// Events at the same time retain their supplied order.
    pub fn with_events(mut self, mut events: Vec<AnimationEvent>) -> Result<Self, String> {
        if events.len() > 65_536
            || events.iter().any(|e| {
                e.name.is_empty() || !e.time.is_finite() || e.time < 0. || e.time > self.duration
            })
        {
            return Err("Invalid animation events".into());
        }
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        self.events = events;
        Ok(self)
    }
    pub fn events(&self) -> &[AnimationEvent] {
        &self.events
    }
    pub fn duration(&self) -> f32 {
        self.duration
    }
    pub fn tracks(&self) -> &[AnimationTrack] {
        &self.tracks
    }

    /// Sample in seconds, clamping each channel to its endpoint keys.
    pub fn sample(&self, skeleton: &Skeleton, time: f32) -> Result<Vec<JointPose>, String> {
        if !time.is_finite() || skeleton.joints().len() != self.joint_count {
            return Err("Invalid animation time or skeleton".into());
        }
        let mut pose = skeleton.rest_pose();
        for track in &self.tracks {
            let v = track.sample(time)?;
            let joint = &mut pose[track.joint];
            match track.property {
                TrackProperty::Translation => joint.translation = [v[0], v[1], v[2]],
                TrackProperty::Scale => joint.scale = [v[0], v[1], v[2]],
                TrackProperty::Rotation => joint.rotation = Rotation::from_xyzw(v)?,
            }
        }
        for joint in &pose {
            joint.validate()?;
        }
        Ok(pose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Joint;
    fn skeleton() -> Skeleton {
        Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap()
    }
    fn track(mode: Interpolation) -> AnimationTrack {
        AnimationTrack::new(
            0,
            TrackProperty::Translation,
            mode,
            vec![
                Keyframe::new(0., [0.; 4]),
                Keyframe::new(2., [4., 0., 0., 0.]),
            ],
        )
        .unwrap()
    }
    #[test]
    fn samples_linear_step_and_endpoints() {
        for (mode, expected) in [(Interpolation::Linear, 2.), (Interpolation::Step, 0.)] {
            let clip = AnimationClip::new("walk".into(), 1, vec![track(mode)]).unwrap();
            assert_eq!(
                clip.sample(&skeleton(), 1.).unwrap()[0].translation[0],
                expected
            );
            assert_eq!(clip.sample(&skeleton(), 5.).unwrap()[0].translation[0], 4.);
            assert_eq!(clip.sample(&skeleton(), -1.).unwrap()[0].translation[0], 0.);
        }
    }
    #[test]
    fn cubic_uses_time_scaled_tangents() {
        let mut a = Keyframe::new(0., [0.; 4]);
        a.outgoing[0] = 2.;
        let t = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Cubic,
            vec![a, Keyframe::new(2., [0.; 4])],
        )
        .unwrap();
        assert!((t.sample(1.).unwrap()[0] - 0.5).abs() < 1e-6);
    }
    #[test]
    fn rejects_duplicate_keys_and_channels() {
        let key = Keyframe::new(0., [0.; 4]);
        assert!(AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![key, key]
        )
        .is_err());
        assert!(AnimationClip::new(
            "bad".into(),
            1,
            vec![track(Interpolation::Linear), track(Interpolation::Step)]
        )
        .is_err());
    }
}
