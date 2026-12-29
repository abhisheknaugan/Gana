use crate::{JointPose, JointRotationOffsets, Rotation, Skeleton};
use std::sync::Arc;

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
        if keys.is_empty() {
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
    joint_tracks: Arc<[[u32; 3]]>,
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
        let mut joint_tracks = vec![[u32::MAX; 3]; joint_count];
        let mut duration: f32 = 0.;
        for (index, track) in tracks.iter().enumerate() {
            if track.joint >= joint_count {
                return Err("Invalid or duplicate animation channel".into());
            }
            let channel = match track.property {
                TrackProperty::Translation => 0,
                TrackProperty::Rotation => 1,
                TrackProperty::Scale => 2,
            };
            let slot = &mut joint_tracks[track.joint][channel];
            if *slot != u32::MAX {
                return Err("Invalid or duplicate animation channel".into());
            }
            *slot = index as u32;
            duration = duration.max(track.keys.last().unwrap().time);
        }
        Ok(Self {
            name,
            tracks,
            joint_tracks: joint_tracks.into(),
            duration,
            joint_count,
            events: Vec::new(),
        })
    }
    /// Events at the same time retain their supplied order.
    pub fn with_events(mut self, mut events: Vec<AnimationEvent>) -> Result<Self, String> {
        if events.iter().any(|e| {
            e.name.is_empty() || !e.time.is_finite() || e.time < 0. || e.time > self.duration
        }) {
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

    /// Change the interpolation of one rotation channel without altering its keys.
    pub fn with_joint_rotation_interpolation(
        &self,
        joint: usize,
        interpolation: Interpolation,
    ) -> Result<Self, String> {
        let mut tracks = self.tracks.clone();
        let track = tracks
            .iter_mut()
            .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
            .ok_or("Joint has no rotation channel")?;
        *track = AnimationTrack::new(
            joint,
            TrackProperty::Rotation,
            interpolation,
            track.keys.clone(),
        )?;
        Self::new(self.name.clone(), self.joint_count, tracks)?.with_events(self.events.clone())
    }

    /// Fit cubic rotation tangents using neighboring keys and consistent quaternion signs.
    pub fn with_smoothed_joint_rotation(&self, joint: usize) -> Result<Self, String> {
        let mut tracks = self.tracks.clone();
        let track = tracks
            .iter_mut()
            .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
            .ok_or("Joint has no rotation channel")?;
        let mut keys = track.keys.clone();
        for i in 1..keys.len() {
            let dot: f32 = (0..4)
                .map(|c| keys[i - 1].value[c] * keys[i].value[c])
                .sum();
            if dot < 0. {
                for c in 0..4 {
                    keys[i].value[c] *= -1.;
                    keys[i].incoming[c] *= -1.;
                    keys[i].outgoing[c] *= -1.;
                }
            }
        }
        for i in 0..keys.len() {
            let left = i.saturating_sub(1);
            let right = (i + 1).min(keys.len() - 1);
            let mut tangent = [0.; 4];
            if left != right {
                let dt = keys[right].time - keys[left].time;
                for (c, value) in tangent.iter_mut().enumerate() {
                    *value = (keys[right].value[c] - keys[left].value[c]) / dt;
                }
                let radial: f32 = (0..4).map(|c| tangent[c] * keys[i].value[c]).sum();
                for (c, value) in tangent.iter_mut().enumerate() {
                    *value -= radial * keys[i].value[c];
                }
            }
            keys[i].incoming = tangent;
            keys[i].outgoing = tangent;
        }
        *track = AnimationTrack::new(joint, TrackProperty::Rotation, Interpolation::Cubic, keys)?;
        Self::new(self.name.clone(), self.joint_count, tracks)?.with_events(self.events.clone())
    }
    pub fn joint_count(&self) -> usize {
        self.joint_count
    }

    /// Insert or replace a local rotation key without modifying the source clip.
    /// Existing cubic key tangents are retained. New cubic keys use zero tangents.
    pub fn with_joint_rotation_key(
        &self,
        skeleton: &Skeleton,
        joint: usize,
        time: f32,
        rotation: Rotation,
    ) -> Result<Self, String> {
        if skeleton.joints().len() != self.joint_count
            || joint >= self.joint_count
            || !time.is_finite()
            || time < 0.
            || time > self.duration
        {
            return Err("Invalid animation rotation key".into());
        }
        let mut tracks = self.tracks.clone();
        if let Some(track) = tracks
            .iter_mut()
            .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
        {
            let mut keys = track.keys.clone();
            let index = keys.partition_point(|key| key.time < time);
            if keys.get(index).is_some_and(|key| key.time == time) {
                keys[index].value = rotation.xyzw();
            } else {
                keys.insert(index, Keyframe::new(time, rotation.xyzw()));
            }
            *track =
                AnimationTrack::new(joint, TrackProperty::Rotation, track.interpolation, keys)?;
        } else {
            let mut keys = Vec::new();
            if time > 0. {
                keys.push(Keyframe::new(
                    0.,
                    skeleton.joints()[joint].rest.rotation.xyzw(),
                ));
            }
            keys.push(Keyframe::new(time, rotation.xyzw()));
            tracks.push(AnimationTrack::new(
                joint,
                TrackProperty::Rotation,
                Interpolation::Linear,
                keys,
            )?);
        }
        Self::new(self.name.clone(), self.joint_count, tracks)?.with_events(self.events.clone())
    }

    /// Remove an existing rotation key while preserving the clip duration.
    pub fn without_joint_rotation_key(&self, joint: usize, time: f32) -> Result<Self, String> {
        self.edit_joint_rotation_keys(joint, time, None)
    }

    /// Move an existing rotation key without changing its value or tangents.
    pub fn with_retimed_joint_rotation_key(
        &self,
        joint: usize,
        time: f32,
        new_time: f32,
    ) -> Result<Self, String> {
        self.edit_joint_rotation_keys(joint, time, Some(new_time))
    }

    /// Copy a rotation key, including its cubic tangents, within the clip.
    pub fn with_duplicated_joint_rotation_key(
        &self,
        joint: usize,
        time: f32,
        new_time: f32,
    ) -> Result<Self, String> {
        if !new_time.is_finite() || new_time < 0. || new_time > self.duration {
            return Err("Invalid rotation key time".into());
        }
        let mut tracks = self.tracks.clone();
        let track = tracks
            .iter_mut()
            .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
            .ok_or("Joint has no rotation channel")?;
        let mut keys = track.keys.clone();
        let mut key = *keys
            .iter()
            .find(|key| key.time == time)
            .ok_or("Rotation key not found")?;
        let index = keys.partition_point(|key| key.time < new_time);
        if keys.get(index).is_some_and(|key| key.time == new_time) {
            return Err("A rotation key already exists at that time".into());
        }
        key.time = new_time;
        keys.insert(index, key);
        *track = AnimationTrack::new(joint, TrackProperty::Rotation, track.interpolation, keys)?;
        Self::new(self.name.clone(), self.joint_count, tracks)?.with_events(self.events.clone())
    }

    fn edit_joint_rotation_keys(
        &self,
        joint: usize,
        time: f32,
        new_time: Option<f32>,
    ) -> Result<Self, String> {
        if !time.is_finite()
            || new_time.is_some_and(|t| !t.is_finite() || t < 0. || t > self.duration)
        {
            return Err("Invalid rotation key time".into());
        }
        let mut tracks = self.tracks.clone();
        let track = tracks
            .iter_mut()
            .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
            .ok_or("Joint has no rotation channel")?;
        let mut keys = track.keys.clone();
        let index = keys
            .iter()
            .position(|key| key.time == time)
            .ok_or("Rotation key not found")?;
        let mut key = keys.remove(index);
        if let Some(new_time) = new_time {
            if keys.iter().any(|key| key.time == new_time) {
                return Err("A rotation key already exists at that time".into());
            }
            key.time = new_time;
            keys.push(key);
            keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        if keys.is_empty() {
            return Err("Cannot remove the only key in a rotation channel".into());
        }
        *track = AnimationTrack::new(joint, TrackProperty::Rotation, track.interpolation, keys)?;
        let edited = Self::new(self.name.clone(), self.joint_count, tracks)?;
        if edited.duration != self.duration {
            return Err("Editing this key would change the clip duration".into());
        }
        edited.with_events(self.events.clone())
    }

    /// Post-compose named local rotation offsets onto every key in the clip.
    /// Cubic quaternion tangents receive the same linear multiplication.
    pub fn with_joint_rotation_offsets(
        &self,
        skeleton: &Skeleton,
        offsets: &JointRotationOffsets,
    ) -> Result<Self, String> {
        if skeleton.joints().len() != self.joint_count {
            return Err("Animation skeleton size mismatch".into());
        }
        let names: std::collections::HashMap<_, _> = skeleton
            .joints()
            .iter()
            .enumerate()
            .map(|(i, joint)| (joint.name.as_str(), i))
            .collect();
        let mut tracks = self.tracks.clone();
        let multiply = |a: [f32; 4], b: [f32; 4]| {
            let [x, y, z, w] = a;
            let [i, j, k, r] = b;
            [
                w * i + x * r + y * k - z * j,
                w * j - x * k + y * r + z * i,
                w * k + x * j - y * i + z * r,
                w * r - x * i - y * j - z * k,
            ]
        };
        for (name, &offset) in offsets.joints() {
            let joint = *names
                .get(name.as_str())
                .ok_or_else(|| format!("Unknown joint {name}"))?;
            if let Some(track) = tracks
                .iter_mut()
                .find(|t| t.joint == joint && t.property == TrackProperty::Rotation)
            {
                let keys = track
                    .keys
                    .iter()
                    .map(|key| Keyframe {
                        time: key.time,
                        value: multiply(key.value, offset.xyzw()),
                        incoming: multiply(key.incoming, offset.xyzw()),
                        outgoing: multiply(key.outgoing, offset.xyzw()),
                    })
                    .collect();
                *track =
                    AnimationTrack::new(joint, TrackProperty::Rotation, track.interpolation, keys)?;
            } else {
                let rotation = skeleton.joints()[joint].rest.rotation.compose(offset);
                tracks.push(AnimationTrack::new(
                    joint,
                    TrackProperty::Rotation,
                    Interpolation::Step,
                    vec![Keyframe::new(0., rotation.xyzw())],
                )?);
            }
        }
        Self::new(self.name.clone(), self.joint_count, tracks)?.with_events(self.events.clone())
    }

    fn apply_track(track: &AnimationTrack, joint: &mut JointPose, time: f32) -> Result<(), String> {
        let v = track.sample(time)?;
        match track.property {
            TrackProperty::Translation => joint.translation = [v[0], v[1], v[2]],
            TrackProperty::Scale => joint.scale = [v[0], v[1], v[2]],
            TrackProperty::Rotation => joint.rotation = Rotation::from_xyzw(v)?,
        }
        Ok(())
    }

    /// Sample one local joint without allocating a full skeleton pose.
    pub fn sample_joint(
        &self,
        skeleton: &Skeleton,
        joint: usize,
        time: f32,
    ) -> Result<JointPose, String> {
        if !time.is_finite()
            || skeleton.joints().len() != self.joint_count
            || joint >= self.joint_count
        {
            return Err("Invalid animation time, joint or skeleton".into());
        }
        let mut pose = skeleton.joints()[joint].rest;
        for &index in &self.joint_tracks[joint] {
            if index != u32::MAX {
                Self::apply_track(&self.tracks[index as usize], &mut pose, time)?;
            }
        }
        pose.validate()?;
        Ok(pose)
    }

    /// Sample in seconds, clamping each channel to its endpoint keys.
    pub fn sample(&self, skeleton: &Skeleton, time: f32) -> Result<Vec<JointPose>, String> {
        if !time.is_finite() || skeleton.joints().len() != self.joint_count {
            return Err("Invalid animation time or skeleton".into());
        }
        let mut pose = skeleton.rest_pose();
        for track in &self.tracks {
            Self::apply_track(track, &mut pose[track.joint], time)?;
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
    #[test]
    fn smoothing_rotation_uses_continuous_signs_and_tangent_plane() {
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0., 0., 0., 1.]),
                Keyframe::new(0.5, [0., 0., -0.6, -0.8]),
                Keyframe::new(1., [0., 0., 1., 0.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track]).unwrap();
        let smooth = clip.with_smoothed_joint_rotation(0).unwrap();
        assert_eq!(smooth.tracks()[0].interpolation(), Interpolation::Cubic);
        let keys = smooth.tracks()[0].keys();
        assert!(keys[1].value[2] > 0.);
        for key in keys {
            let dot: f32 = (0..4).map(|c| key.value[c] * key.outgoing[c]).sum();
            assert!(dot.abs() < 1e-5);
            assert_eq!(key.incoming, key.outgoing);
        }
        assert_eq!(clip.tracks()[0].interpolation(), Interpolation::Linear);
        assert!(smooth.sample_joint(&skeleton(), 0, 0.25).is_ok());
        assert!(clip.with_smoothed_joint_rotation(1).is_err());
    }
    #[test]
    fn rotation_interpolation_changes_sampling_without_changing_keys() {
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0., 0., 0., 1.]),
                Keyframe::new(1., [0., 0., 1., 0.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let step = clip
            .with_joint_rotation_interpolation(0, Interpolation::Step)
            .unwrap();
        assert_eq!(step.tracks()[0].keys(), clip.tracks()[0].keys());
        assert_eq!(step.events(), clip.events());
        assert_ne!(
            step.sample_joint(&skeleton(), 0, 0.5).unwrap().rotation,
            clip.sample_joint(&skeleton(), 0, 0.5).unwrap().rotation
        );
        assert!(clip
            .with_joint_rotation_interpolation(1, Interpolation::Cubic)
            .is_err());
    }
    #[test]
    fn rotation_key_retiming_and_removal_preserve_duration_and_events() {
        let mut middle = Keyframe::new(0.5, [0., 0., 0., 1.]);
        middle.outgoing = [0.2, 0., 0., 0.];
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Cubic,
            vec![
                Keyframe::new(0., [0., 0., 0., 1.]),
                middle,
                Keyframe::new(1., [0., 0., 0., 1.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let moved = clip.with_retimed_joint_rotation_key(0, 0.5, 0.25).unwrap();
        let copied = clip
            .with_duplicated_joint_rotation_key(0, 0.5, 0.75)
            .unwrap();
        assert_eq!(copied.tracks()[0].keys()[2].outgoing, middle.outgoing);
        assert_eq!(copied.events(), clip.events());
        assert_eq!(copied.duration(), clip.duration());
        assert!(clip.with_duplicated_joint_rotation_key(0, 0.5, 1.).is_err());
        assert_eq!(moved.tracks()[0].keys()[1].outgoing, middle.outgoing);
        assert_eq!(moved.events(), clip.events());
        let removed = moved.without_joint_rotation_key(0, 0.25).unwrap();
        assert_eq!(removed.tracks()[0].keys().len(), 2);
        assert_eq!(removed.duration(), 1.);
        assert!(clip.with_retimed_joint_rotation_key(0, 0.5, 1.).is_err());
        assert!(clip
            .with_retimed_joint_rotation_key(0, 0.5, f32::NAN)
            .is_err());
        assert!(clip.without_joint_rotation_key(0, 1.).is_err());
        assert!(clip.without_joint_rotation_key(0, 0.3).is_err());
    }
    #[test]
    fn rotation_keys_insert_replace_and_preserve_events() {
        let rig = skeleton();
        let mut first = Keyframe::new(0., [0., 0., 0., 1.]);
        first.outgoing = [0.1, 0., 0., 0.];
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Cubic,
            vec![first, Keyframe::new(1., [0., 0., 0.6, 0.8])],
        )
        .unwrap();
        let clip = AnimationClip::new("turn".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "step".into(),
            }])
            .unwrap();
        let rotation = Rotation::from_xyzw([0., 0.4, 0., 1.]).unwrap();
        let inserted = clip
            .with_joint_rotation_key(&rig, 0, 0.5, rotation)
            .unwrap();
        assert_eq!(clip.tracks()[0].keys().len(), 2);
        assert_eq!(inserted.tracks()[0].keys().len(), 3);
        assert_eq!(inserted.tracks()[0].keys()[0].outgoing, first.outgoing);
        assert_eq!(inserted.events(), clip.events());
        let replaced = inserted
            .with_joint_rotation_key(&rig, 0, 0.5, Rotation::default())
            .unwrap();
        assert_eq!(replaced.tracks()[0].keys().len(), 3);
        assert!(clip.with_joint_rotation_key(&rig, 1, 0., rotation).is_err());
        assert!(clip
            .with_joint_rotation_key(&rig, 0, f32::NAN, rotation)
            .is_err());
        assert!(clip.with_joint_rotation_key(&rig, 0, 2., rotation).is_err());
    }

    #[test]
    fn rotation_key_creates_missing_channel_from_rest_pose() {
        let rig = skeleton();
        let clip =
            AnimationClip::new("move".into(), 1, vec![track(Interpolation::Linear)]).unwrap();
        let rotation = Rotation::from_xyzw([0.2, 0., 0., 1.]).unwrap();
        let keyed = clip.with_joint_rotation_key(&rig, 0, 1., rotation).unwrap();
        let keys = keyed
            .tracks()
            .iter()
            .find(|t| t.property() == TrackProperty::Rotation)
            .unwrap()
            .keys();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].value, Rotation::default().xyzw());
        assert_eq!(keys[1].value, rotation.xyzw());
    }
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
    fn joint_sampling_matches_full_pose_and_validates_inputs() {
        let rig = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "child".into(),
                parent: Some(0),
                rest: JointPose {
                    translation: [2., 0., 0.],
                    ..Default::default()
                },
            },
        ])
        .unwrap();
        let child = AnimationTrack::new(
            1,
            TrackProperty::Scale,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [1., 1., 1., 0.]),
                Keyframe::new(2., [2., 3., 4., 0.]),
            ],
        )
        .unwrap();
        let clip = AnimationClip::new("test".into(), 2, vec![track(Interpolation::Linear), child])
            .unwrap();
        for time in [-1., 0., 0.5, 2., 3.] {
            let pose = clip.sample(&rig, time).unwrap();
            for (joint, expected) in pose.iter().enumerate() {
                assert_eq!(clip.sample_joint(&rig, joint, time).unwrap(), *expected);
            }
        }
        assert!(clip.sample_joint(&rig, 2, 0.).is_err());
        assert!(clip.sample_joint(&rig, 0, f32::NAN).is_err());
        assert!(clip.sample_joint(&skeleton(), 0, 0.).is_err());
    }
    #[test]
    fn indexed_joint_channels_survive_clip_edits() {
        let rig = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "child".into(),
                parent: Some(0),
                rest: JointPose::default(),
            },
        ])
        .unwrap();
        let track = |joint, property, value| {
            AnimationTrack::new(
                joint,
                property,
                Interpolation::Linear,
                vec![Keyframe::new(0., value)],
            )
            .unwrap()
        };
        let tracks = vec![
            track(1, TrackProperty::Scale, [2., 3., 4., 0.]),
            track(0, TrackProperty::Translation, [1., 2., 3., 0.]),
            track(1, TrackProperty::Rotation, [0., 0., 0., 1.]),
            track(1, TrackProperty::Translation, [3., 2., 1., 0.]),
        ];
        let clip = AnimationClip::new("test".into(), 2, tracks.clone()).unwrap();
        let edited = clip
            .with_joint_rotation_interpolation(1, Interpolation::Step)
            .unwrap();
        for clip in [&clip, &edited] {
            let pose = clip.sample(&rig, 0.5).unwrap();
            for (joint, expected) in pose.iter().enumerate() {
                assert_eq!(clip.sample_joint(&rig, joint, 0.5).unwrap(), *expected);
            }
        }
        let mut duplicate = tracks;
        duplicate.push(track(1, TrackProperty::Scale, [1., 1., 1., 0.]));
        assert!(AnimationClip::new("duplicate".into(), 2, duplicate).is_err());
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn joint_sampling_benchmark() {
        use std::{hint::black_box, time::Instant};
        let count: usize = 256;
        let rig = Skeleton::new(
            (0..count)
                .map(|i| Joint {
                    name: format!("joint {i}"),
                    parent: i.checked_sub(1),
                    rest: JointPose::default(),
                })
                .collect(),
        )
        .unwrap();
        let tracks = (0..count)
            .map(|i| {
                AnimationTrack::new(
                    i,
                    TrackProperty::Translation,
                    Interpolation::Linear,
                    vec![
                        Keyframe::new(0., [0.; 4]),
                        Keyframe::new(2., [1., 0., 0., 0.]),
                    ],
                )
                .unwrap()
            })
            .collect();
        let clip = AnimationClip::new("benchmark".into(), count, tracks).unwrap();
        for joint_only in [false, true] {
            let start = Instant::now();
            for _ in 0..1000 {
                if joint_only {
                    black_box(clip.sample_joint(black_box(&rig), 0, 1.).unwrap());
                } else {
                    black_box(clip.sample(black_box(&rig), 1.).unwrap());
                }
            }
            println!(
                "joint_only={joint_only}: 256 joints, 1000 samples in {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    #[ignore = "manual indexed joint sampling benchmark"]
    fn benchmark_indexed_joint_sampling() {
        use std::{hint::black_box, time::Instant};
        let count: usize = 1024;
        let rig = Skeleton::new(
            (0..count)
                .map(|i| Joint {
                    name: format!("joint {i}"),
                    parent: i.checked_sub(1),
                    rest: JointPose::default(),
                })
                .collect(),
        )
        .unwrap();
        let tracks = (0..count)
            .map(|i| {
                AnimationTrack::new(
                    i,
                    TrackProperty::Translation,
                    Interpolation::Linear,
                    vec![
                        Keyframe::new(0., [0.; 4]),
                        Keyframe::new(2., [1., 0., 0., 0.]),
                    ],
                )
                .unwrap()
            })
            .collect();
        let clip = AnimationClip::new("benchmark".into(), count, tracks).unwrap();
        let start = Instant::now();
        for _ in 0..10_000 {
            let mut pose = rig.joints()[count - 1].rest;
            for track in black_box(&clip)
                .tracks
                .iter()
                .filter(|t| t.joint == count - 1)
            {
                AnimationClip::apply_track(track, &mut pose, 1.).unwrap();
            }
            pose.validate().unwrap();
            black_box(pose);
        }
        let scan = start.elapsed();
        let start = Instant::now();
        for _ in 0..10_000 {
            black_box(clip.sample_joint(black_box(&rig), count - 1, 1.).unwrap());
        }
        eprintln!(
            "1024 tracks, 10000 joint samples: scan {scan:?}, indexed {:?}",
            start.elapsed()
        );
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
    fn baking_offsets_preserves_samples_and_events() {
        let rig = Skeleton::new(vec![
            Joint {
                name: "root".into(),
                parent: None,
                rest: JointPose::default(),
            },
            Joint {
                name: "child".into(),
                parent: Some(0),
                rest: JointPose::default(),
            },
        ])
        .unwrap();
        let mut first = Keyframe::new(0., [0., 0., 0., 1.]);
        first.outgoing = [0.1, 0.2, 0., 0.];
        let rotation = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Cubic,
            vec![first, Keyframe::new(2., [0., 0., 0.6, 0.8])],
        )
        .unwrap();
        let clip = AnimationClip::new("test".into(), 2, vec![rotation])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 1.,
                name: "step".into(),
            }])
            .unwrap();
        let offset = Rotation::from_xyzw([0.3, 0., 0., 0.9]).unwrap();
        let offsets =
            JointRotationOffsets::new([("root".into(), offset), ("child".into(), offset)]).unwrap();
        let baked = clip.with_joint_rotation_offsets(&rig, &offsets).unwrap();
        assert_eq!(baked.events(), clip.events());
        for time in [0., 0.25, 1., 1.75, 2.] {
            let original = clip.sample(&rig, time).unwrap();
            let actual = baked.sample(&rig, time).unwrap();
            for (before, after) in original.iter().zip(actual) {
                let expected = before.rotation.compose(offset).xyzw();
                assert!(expected
                    .iter()
                    .zip(after.rotation.xyzw())
                    .all(|(a, b)| (a - b).abs() < 1e-5));
            }
        }
        let unknown = JointRotationOffsets::new([("missing".into(), offset)]).unwrap();
        assert!(clip.with_joint_rotation_offsets(&rig, &unknown).is_err());
        assert!(clip
            .with_joint_rotation_offsets(&skeleton(), &offsets)
            .is_err());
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
