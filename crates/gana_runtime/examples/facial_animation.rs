use gana_core::{
    Affine, Interpolation, MorphAnimation, MorphDelta, MorphKey, MorphTarget, SkinWeights,
};
use gana_runtime::{morph_and_skin_vertices, FacialAnimator};

fn main() -> Result<(), String> {
    let targets = vec![MorphTarget::new(
        "smile".into(),
        1,
        vec![MorphDelta {
            vertex: 0,
            position: [0., 1., 0.],
            normal: [0.; 3],
        }],
    )?];
    let key = |time, value| MorphKey {
        time,
        values: vec![value],
        incoming: vec![0.],
        outgoing: vec![0.],
    };
    let clip = MorphAnimation::new(
        "smile".into(),
        Interpolation::Linear,
        vec![key(0., 0.), key(1., 1.)],
        1,
    )?;
    let mut face = FacialAnimator::new(&targets, vec![clip])?;
    face.play("smile", false, 0.)?;
    face.seek(0.5)?;
    let weights = face.weights()?;
    let skin = SkinWeights::new([0; 4], [1., 0., 0., 0.], 1)?;
    let vertices = morph_and_skin_vertices(
        &[[0.; 3]],
        &[[0., 1., 0.]],
        &targets,
        &weights,
        &[skin],
        &[Affine::default()],
    )?;
    println!(
        "Expression weights: {weights:?}, vertex: {:?}",
        vertices.positions[0]
    );
    Ok(())
}
