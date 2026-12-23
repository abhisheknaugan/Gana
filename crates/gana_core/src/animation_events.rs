use crate::animation_document::{decode_name, encode_name};
use crate::{AnimationClip, AnimationEvent};
use std::fmt::Write;

const HEADER: &str = "gana-animation-events 1";
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_EVENTS: usize = 65_536;

/// Editable event list that can be applied to a compatible skeletal clip.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationEventDocument {
    events: Vec<AnimationEvent>,
}

impl AnimationEventDocument {
    pub const MAX_BYTES: usize = MAX_BYTES;

    pub fn new(mut events: Vec<AnimationEvent>) -> Result<Self, String> {
        if events.len() > MAX_EVENTS
            || events.iter().any(|event| {
                !event.time.is_finite()
                    || event.time < 0.
                    || event.name.is_empty()
                    || event.name.len() > 1024
            })
        {
            return Err("Invalid animation events".into());
        }
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(Self { events })
    }

    pub fn events(&self) -> &[AnimationEvent] {
        &self.events
    }

    pub fn apply(&self, clip: &AnimationClip) -> Result<AnimationClip, String> {
        clip.clone().with_events(self.events.clone())
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut text = format!("{HEADER}\n");
        for event in &self.events {
            writeln!(
                &mut text,
                "event {} {}",
                event.time,
                encode_name(&event.name)?
            )
            .map_err(|e| e.to_string())?;
            if text.len() > MAX_BYTES {
                return Err("Animation event document too large".into());
            }
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Animation event document too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported animation event document".into());
        }
        let mut events = Vec::new();
        for line in lines {
            if events.len() >= MAX_EVENTS {
                return Err("Too many animation events".into());
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() != 3 || fields[0] != "event" {
                return Err("Invalid animation event record".into());
            }
            events.push(AnimationEvent {
                time: fields[1]
                    .parse()
                    .map_err(|_| "Invalid animation event time")?,
                name: decode_name(fields[2])?,
            });
        }
        Self::new(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnimationTrack, Interpolation, Keyframe, TrackProperty};

    #[test]
    fn event_document_round_trip_and_clip_validation() {
        let events = AnimationEventDocument::new(vec![
            AnimationEvent {
                time: 1.,
                name: "step 左".into(),
            },
            AnimationEvent {
                time: 0.5,
                name: "first".into(),
            },
            AnimationEvent {
                time: 1.,
                name: "second".into(),
            },
        ])
        .unwrap();
        let restored = AnimationEventDocument::decode(&events.encode().unwrap()).unwrap();
        assert_eq!(restored, events);
        assert_eq!(restored.events()[1].name, "step 左");
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![Keyframe::new(0., [0.; 4]), Keyframe::new(1., [1.; 4])],
        )
        .unwrap();
        let clip = AnimationClip::new("walk".into(), 1, vec![track]).unwrap();
        assert_eq!(restored.apply(&clip).unwrap().events().len(), 3);
        let late = AnimationEventDocument::new(vec![AnimationEvent {
            time: 2.,
            name: "late".into(),
        }])
        .unwrap();
        assert!(late.apply(&clip).is_err());
        assert!(clip.events().is_empty());
    }

    #[test]
    fn event_document_rejects_invalid_records() {
        for text in [
            "gana-animation-events 2\n",
            "gana-animation-events 1\nevent NaN 61\n",
            "gana-animation-events 1\nevent -1 61\n",
            "gana-animation-events 1\nevent 0 -\n",
            "gana-animation-events 1\nevent 0 xyz\n",
        ] {
            assert!(AnimationEventDocument::decode(text).is_err());
        }
    }
}
