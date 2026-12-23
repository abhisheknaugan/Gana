use crate::{AnimationClip, JointPose, MorphAnimation, MorphTarget, Skeleton};

/// A skeletal clip and optional facial animation exchanged as one take.
#[derive(Clone, Debug)]
pub struct CharacterTake {
    pub skeletal: AnimationClip,
    pub morph: Option<MorphAnimation>,
}

#[derive(Clone, Debug)]
pub struct CharacterTakePose {
    pub joints: Vec<JointPose>,
    pub morph_weights: Vec<f32>,
}

impl CharacterTake {
    pub const MAX_DOCUMENT_BYTES: usize =
        AnimationClip::MAX_BOUND_DOCUMENT_BYTES + MorphAnimation::MAX_DOCUMENT_BYTES + 128;

    /// The take holds each channel at its last key until the longer track ends.
    pub fn duration(&self) -> f32 {
        self.skeletal
            .duration()
            .max(self.morph.as_ref().map_or(0., MorphAnimation::duration))
    }

    pub fn sample(
        &self,
        skeleton: &Skeleton,
        rest_weights: &[f32],
        time: f32,
    ) -> Result<CharacterTakePose, String> {
        if !time.is_finite()
            || time < 0.
            || rest_weights.len() > 128
            || rest_weights.iter().any(|v| !v.is_finite())
            || self
                .morph
                .as_ref()
                .is_some_and(|m| m.weight_count() != rest_weights.len())
        {
            return Err("Invalid character take sample".into());
        }
        let joints = self.skeletal.sample(skeleton, time)?;
        let morph_weights = match &self.morph {
            Some(morph) => morph.sample(time)?,
            None => rest_weights.to_vec(),
        };
        Ok(CharacterTakePose {
            joints,
            morph_weights,
        })
    }

    pub fn encode(&self, skeleton: &Skeleton, targets: &[MorphTarget]) -> Result<String, String> {
        let skeletal = self.skeletal.encode_for_skeleton(skeleton)?;
        let morph = self
            .morph
            .as_ref()
            .map(|m| m.encode_for_targets(targets))
            .transpose()?
            .unwrap_or_default();
        let text = format!(
            "gana-character-take 1\n{} {}\n{}{}",
            skeletal.len(),
            morph.len(),
            skeletal,
            morph
        );
        if text.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Character take is too large".into());
        }
        Ok(text)
    }

    pub fn decode(
        text: &str,
        skeleton: &Skeleton,
        targets: &[MorphTarget],
    ) -> Result<Self, String> {
        if text.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Character take is too large".into());
        }
        let (header, rest) = text.split_once('\n').ok_or("Missing take header")?;
        if header != "gana-character-take 1" {
            return Err("Unsupported character take".into());
        }
        let (lengths, body) = rest.split_once('\n').ok_or("Missing take lengths")?;
        let mut fields = lengths.split_whitespace();
        let mut length = || {
            fields
                .next()
                .ok_or("Missing take length")?
                .parse::<usize>()
                .map_err(|_| "Invalid take length")
        };
        let skeletal_len = length()?;
        let morph_len = length()?;
        if fields.next().is_some() || skeletal_len.checked_add(morph_len) != Some(body.len()) {
            return Err("Invalid take lengths".into());
        }
        let skeletal_text = body.get(..skeletal_len).ok_or("Invalid take boundary")?;
        let morph_text = body.get(skeletal_len..).ok_or("Invalid take boundary")?;
        let skeletal = AnimationClip::decode_for_skeleton(skeletal_text, skeleton)?;
        let morph = if morph_len == 0 {
            None
        } else {
            Some(MorphAnimation::decode_for_targets(morph_text, targets)?)
        };
        Ok(Self { skeletal, morph })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnimationTrack, Interpolation, Joint, JointPose, Keyframe, TrackProperty};

    #[test]
    fn take_samples_longer_morph_and_holds_skeletal_end() {
        use crate::MorphKey;
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0.; 4]),
                Keyframe::new(1., [1., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let key = |time, value| MorphKey {
            time,
            values: vec![value],
            incoming: vec![0.],
            outgoing: vec![0.],
        };
        let take = CharacterTake {
            skeletal: AnimationClip::new("walk".into(), 1, vec![track]).unwrap(),
            morph: Some(
                MorphAnimation::new(
                    "face".into(),
                    Interpolation::Linear,
                    vec![key(0., 0.), key(2., 1.)],
                    1,
                )
                .unwrap(),
            ),
        };
        assert_eq!(take.duration(), 2.);
        let pose = take.sample(&skeleton, &[0.], 1.5).unwrap();
        assert_eq!(pose.joints[0].translation, [1., 0., 0.]);
        assert_eq!(pose.morph_weights, [0.75]);
        assert!(take.sample(&skeleton, &[], 0.).is_err());
        assert!(take.sample(&skeleton, &[0.], f32::NAN).is_err());
    }

    #[test]
    fn character_take_round_trips_and_rejects_bad_lengths() {
        let skeleton = Skeleton::new(vec![Joint {
            name: "root".into(),
            parent: None,
            rest: JointPose::default(),
        }])
        .unwrap();
        let track = AnimationTrack::new(
            0,
            TrackProperty::Translation,
            Interpolation::Linear,
            vec![
                Keyframe::new(0., [0.; 4]),
                Keyframe::new(1., [1., 0., 0., 0.]),
            ],
        )
        .unwrap();
        let take = CharacterTake {
            skeletal: AnimationClip::new("walk".into(), 1, vec![track]).unwrap(),
            morph: None,
        };
        let text = take.encode(&skeleton, &[]).unwrap();
        assert_eq!(
            CharacterTake::decode(&text, &skeleton, &[])
                .unwrap()
                .skeletal
                .duration(),
            1.
        );
        assert!(CharacterTake::decode(
            &text.replace(
                "gana-character-take 1\n",
                "gana-character-take 1\n99999999999999999999 0\n"
            ),
            &skeleton,
            &[]
        )
        .is_err());
        assert!(CharacterTake::decode(&(text + "extra"), &skeleton, &[]).is_err());
    }
}
