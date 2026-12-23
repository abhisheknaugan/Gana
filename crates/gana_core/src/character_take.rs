use crate::{AnimationClip, MorphAnimation, MorphTarget, Skeleton};

/// A skeletal clip and optional facial animation exchanged as one take.
#[derive(Clone, Debug)]
pub struct CharacterTake {
    pub skeletal: AnimationClip,
    pub morph: Option<MorphAnimation>,
}

impl CharacterTake {
    pub const MAX_DOCUMENT_BYTES: usize =
        AnimationClip::MAX_BOUND_DOCUMENT_BYTES + MorphAnimation::MAX_DOCUMENT_BYTES + 128;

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
