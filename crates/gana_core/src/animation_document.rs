use crate::{
    AnimationClip, AnimationEvent, AnimationTrack, Interpolation, Keyframe, Skeleton, TrackProperty,
};
use std::fmt::Write;

const HEADER: &str = "gana-animation 1";

fn skeleton_binding(skeleton: &Skeleton) -> Result<String, String> {
    let mut out = String::from("gana-bound-animation 1\n");
    for joint in skeleton.joints() {
        let parent = joint.parent.map_or_else(|| "-".into(), |p| p.to_string());
        write!(&mut out, "joint {} {parent}", encode_name(&joint.name)?)
            .map_err(|e| e.to_string())?;
        for value in joint
            .rest
            .translation
            .into_iter()
            .chain(joint.rest.rotation.xyzw())
            .chain(joint.rest.scale)
        {
            write!(&mut out, " {:08x}", value.to_bits()).map_err(|e| e.to_string())?;
        }
        out.push('\n');
    }
    out.push_str("clip\n");
    Ok(out)
}

pub(crate) fn encode_name(name: &str) -> Result<String, String> {
    if name.len() > 1024 {
        return Err("Animation name too long".into());
    }
    if name.is_empty() {
        return Ok("-".into());
    }
    let mut out = String::new();
    for byte in name.bytes() {
        write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
    }
    Ok(out)
}

pub(crate) fn decode_name(value: &str) -> Result<String, String> {
    if value == "-" {
        return Ok(String::new());
    }
    if value.is_empty()
        || value.len() > 2048
        || !value.len().is_multiple_of(2)
        || !value.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("Invalid animation name".into());
    }
    let bytes = (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

impl AnimationClip {
    /// Bind the clip to the ordered joint names, hierarchy and local rest transforms.
    pub fn encode_for_skeleton(&self, skeleton: &Skeleton) -> Result<String, String> {
        if skeleton.joints().len() != self.joint_count() {
            return Err("Animation skeleton size mismatch".into());
        }
        let mut out = skeleton_binding(skeleton)?;
        out.push_str(&self.encode_document()?);
        Ok(out)
    }

    /// Reject clips authored for a different joint order, hierarchy or rest pose.
    pub fn decode_for_skeleton(text: &str, skeleton: &Skeleton) -> Result<Self, String> {
        let binding = skeleton_binding(skeleton)?;
        let clip = text
            .strip_prefix(&binding)
            .ok_or("Animation skeleton binding mismatch")?;
        let clip = Self::decode_document(clip)?;
        if clip.joint_count() != skeleton.joints().len() {
            return Err("Animation skeleton size mismatch".into());
        }
        Ok(clip)
    }

    /// Encode a skeletal clip. Joint indices refer to the source skeleton order.
    pub fn encode_document(&self) -> Result<String, String> {
        let mut out = format!(
            "{HEADER}\nname {}\njoints {}\ntracks {}\n",
            encode_name(&self.name)?,
            self.joint_count(),
            self.tracks().len()
        );
        for track in self.tracks() {
            let property = match track.property() {
                TrackProperty::Translation => "translation",
                TrackProperty::Rotation => "rotation",
                TrackProperty::Scale => "scale",
            };
            let interpolation = match track.interpolation() {
                Interpolation::Step => "step",
                Interpolation::Linear => "linear",
                Interpolation::Cubic => "cubic",
            };
            writeln!(
                &mut out,
                "track {} {property} {interpolation} {}",
                track.joint(),
                track.keys().len()
            )
            .map_err(|e| e.to_string())?;
            for key in track.keys() {
                write!(&mut out, "key {}", key.time).map_err(|e| e.to_string())?;
                for value in key.value.iter().chain(&key.incoming).chain(&key.outgoing) {
                    write!(&mut out, " {value}").map_err(|e| e.to_string())?;
                }
                out.push('\n');
            }
        }
        writeln!(&mut out, "events {}", self.events().len()).map_err(|e| e.to_string())?;
        for event in self.events() {
            writeln!(
                &mut out,
                "event {} {}",
                event.time,
                encode_name(&event.name)?
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(out)
    }

    pub fn decode_document(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported animation document".into());
        }
        let mut record = |kind: &str, fields: usize| -> Result<Vec<&str>, String> {
            let parts: Vec<_> = lines
                .next()
                .ok_or("Truncated animation document")?
                .split_whitespace()
                .collect();
            if parts.len() != fields + 1 || parts[0] != kind {
                return Err(format!("Invalid animation {kind} record"));
            }
            Ok(parts)
        };
        let name = decode_name(record("name", 1)?[1])?;
        let number = |s: &str| {
            s.parse::<usize>()
                .map_err(|_| "Invalid animation count".to_string())
        };
        let joint_count = number(record("joints", 1)?[1])?;
        let track_count = number(record("tracks", 1)?[1])?;
        if joint_count == 0
            || joint_count > 4096
            || track_count == 0
            || track_count > joint_count * 3
        {
            return Err("Invalid animation dimensions".into());
        }
        let mut tracks = Vec::with_capacity(track_count);
        let mut total = 0usize;
        for _ in 0..track_count {
            let p = record("track", 4)?;
            let joint = number(p[1])?;
            let property = match p[2] {
                "translation" => TrackProperty::Translation,
                "rotation" => TrackProperty::Rotation,
                "scale" => TrackProperty::Scale,
                _ => return Err("Invalid animation property".into()),
            };
            let interpolation = match p[3] {
                "step" => Interpolation::Step,
                "linear" => Interpolation::Linear,
                "cubic" => Interpolation::Cubic,
                _ => return Err("Invalid animation interpolation".into()),
            };
            let count = number(p[4])?;
            total = total.checked_add(count).ok_or("Too many animation keys")?;
            if count == 0 || total > text.len() {
                return Err("Invalid animation key count".into());
            }
            let mut keys = Vec::new();
            keys.try_reserve(count)
                .map_err(|_| "Insufficient memory for animation keys")?;
            for _ in 0..count {
                let p = record("key", 13)?;
                let mut values = [0.; 13];
                for (value, field) in values.iter_mut().zip(&p[1..]) {
                    *value = field.parse().map_err(|_| "Invalid animation number")?;
                }
                keys.push(Keyframe {
                    time: values[0],
                    value: values[1..5].try_into().unwrap(),
                    incoming: values[5..9].try_into().unwrap(),
                    outgoing: values[9..13].try_into().unwrap(),
                });
            }
            tracks.push(AnimationTrack::new(joint, property, interpolation, keys)?);
        }
        let count = number(record("events", 1)?[1])?;
        if count > text.len() {
            return Err("Too many animation events".into());
        }
        let mut events = Vec::new();
        events
            .try_reserve(count)
            .map_err(|_| "Insufficient memory for animation events")?;
        for _ in 0..count {
            let p = record("event", 2)?;
            events.push(AnimationEvent {
                time: p[1].parse().map_err(|_| "Invalid animation event time")?,
                name: decode_name(p[2])?,
            });
        }
        if lines.next().is_some() {
            return Err("Trailing animation records".into());
        }
        Self::new(name, joint_count, tracks)?.with_events(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Joint, JointPose};

    #[test]
    #[ignore = "large animation document round trip"]
    fn dense_animation_exceeds_legacy_key_and_event_limits() {
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let keys = (0..=250_000)
            .map(|i| Keyframe::new(i as f32, [0.; 4]))
            .collect();
        let track = AnimationTrack::new(0, TrackProperty::Translation, Interpolation::Linear, keys)
            .unwrap();
        let events = (0..65_537)
            .map(|_| AnimationEvent {
                time: 1.,
                name: "step".into(),
            })
            .collect();
        let clip = AnimationClip::new("dense".into(), 1, vec![track])
            .unwrap()
            .with_events(events)
            .unwrap();
        let text = clip.encode_for_skeleton(&skeleton).unwrap();
        let restored = AnimationClip::decode_for_skeleton(&text, &skeleton).unwrap();
        assert_eq!(restored.tracks()[0].keys(), clip.tracks()[0].keys());
        assert_eq!(restored.events(), clip.events());
        let events = crate::AnimationEventDocument::new(clip.events().to_vec()).unwrap();
        assert_eq!(
            crate::AnimationEventDocument::decode(&events.encode().unwrap()).unwrap(),
            events
        );
    }

    #[test]
    fn bound_animation_rejects_different_rest_pose_and_joint_names() {
        let joint = Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        };
        let skeleton = Skeleton::new(vec![joint.clone()]).unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Step,
            vec![Keyframe::new(0., [0.; 4])],
        )
        .unwrap();
        let clip = AnimationClip::new("idle".into(), 1, vec![track]).unwrap();
        let text = clip.encode_for_skeleton(&skeleton).unwrap();
        assert!(AnimationClip::decode_for_skeleton(&text, &skeleton).is_ok());
        let mut changed = joint.clone();
        changed.rest.translation[0] = 1.;
        assert!(
            AnimationClip::decode_for_skeleton(&text, &Skeleton::new(vec![changed]).unwrap())
                .is_err()
        );
        let mut changed = joint;
        changed.name = "other".into();
        assert!(
            AnimationClip::decode_for_skeleton(&text, &Skeleton::new(vec![changed]).unwrap())
                .is_err()
        );
    }

    #[test]
    fn animation_document_round_trip_and_validation() {
        let mut key = Keyframe::new(0., [0., 0., 0., 1.]);
        key.outgoing = [0.1, 0.2, 0.3, 0.];
        let track = AnimationTrack::new(
            0,
            TrackProperty::Rotation,
            Interpolation::Cubic,
            vec![key, Keyframe::new(1., [0., 0., 0.6, 0.8])],
        )
        .unwrap();
        let clip = AnimationClip::new("Walk 左".into(), 1, vec![track])
            .unwrap()
            .with_events(vec![AnimationEvent {
                time: 0.5,
                name: "foot step".into(),
            }])
            .unwrap();
        let text = clip.encode_document().unwrap();
        let restored = AnimationClip::decode_document(&text).unwrap();
        assert_eq!(restored.name, clip.name);
        assert_eq!(restored.events(), clip.events());
        assert_eq!(restored.tracks()[0].keys(), clip.tracks()[0].keys());
        assert!(AnimationClip::decode_document(&(text.clone() + "extra\n")).is_err());
        assert!(
            AnimationClip::decode_document(&text.replace("joints 1", "joints 999999")).is_err()
        );
        assert!(AnimationClip::decode_document(&text.replace("key 0 ", "key NaN ")).is_err());
        assert!(AnimationClip::decode_document("gana-animation 2\n").is_err());
    }
}
