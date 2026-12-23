//! Synthetic CPU sampling benchmark for combined character takes.
use gana_core::{
    AnimationClip, AnimationTrack, CharacterTake, Interpolation, Joint, JointPose, Keyframe,
    MorphAnimation, MorphKey, Rotation, Skeleton, TrackProperty,
};
use gana_runtime::{CharacterTakeLod, CharacterTakePlayer, PoseLodSettings};
use std::{hint::black_box, time::Instant};

fn main() -> Result<(), String> {
    let joints: usize = 128;
    let channels = 16;
    let frames = 2_000;
    let skeleton = Skeleton::new(
        (0..joints)
            .map(|i| Joint {
                name: format!("joint_{i}"),
                parent: i.checked_sub(1),
                rest: JointPose::default(),
            })
            .collect(),
    )?;
    let end = Rotation::from_xyzw([0., 0.1, 0., 1.])?.xyzw();
    let tracks = (0..joints)
        .map(|i| {
            AnimationTrack::new(
                i,
                TrackProperty::Rotation,
                Interpolation::Linear,
                vec![Keyframe::new(0., [0., 0., 0., 1.]), Keyframe::new(1., end)],
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let key = |time, value| MorphKey {
        time,
        values: vec![value; channels],
        incoming: vec![0.; channels],
        outgoing: vec![0.; channels],
    };
    let take = CharacterTake {
        skeletal: AnimationClip::new("synthetic".into(), joints, tracks)?,
        morph: Some(MorphAnimation::new(
            "face".into(),
            Interpolation::Linear,
            vec![key(0., 0.), key(1., 1.)],
            channels,
        )?),
    };
    let rest = vec![0.; channels];
    let mut player = CharacterTakePlayer::default();
    let start = Instant::now();
    for _ in 0..frames {
        black_box(player.advance(1. / 60., &take, &skeleton, &rest)?);
    }
    println!(
        "full joints={joints} morphs={channels} frames={frames} mean_us={:.3}",
        start.elapsed().as_secs_f64() * 1e6 / frames as f64
    );
    for distance in [1., 100.] {
        let mut player = CharacterTakePlayer::default();
        let mut lod = CharacterTakeLod::new(PoseLodSettings::default())?;
        let mut samples = 0;
        let start = Instant::now();
        for _ in 0..frames {
            let (pose, events, sampled) =
                lod.update(&mut player, 1. / 60., distance, &take, &skeleton, &rest)?;
            black_box((pose, events));
            samples += usize::from(sampled);
        }
        println!(
            "distance={distance} samples={samples} mean_us={:.3}",
            start.elapsed().as_secs_f64() * 1e6 / frames as f64
        );
    }
    Ok(())
}
