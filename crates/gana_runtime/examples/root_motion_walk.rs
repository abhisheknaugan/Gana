use gana_core::{
    AnimationClip, AnimationEvent, AnimationTrack, HeightField, Interpolation, Joint, JointPose,
    Keyframe, MeshAsset, Rotation, Scene, SceneObject, Skeleton, TerrainAsset, TrackProperty,
    Transform,
};
use gana_runtime::{AnimationPlayer, BoxCollider, Character, CollisionWorld};

fn main() -> Result<(), String> {
    let field = HeightField::flat(33, 33, 1., 0.)?;
    let mut scene = Scene::default();
    let mesh = scene.add_asset(MeshAsset::new("Terrain".into(), field.to_mesh()?)?)?;
    scene.terrains.push(TerrainAsset { mesh, field });
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(mesh),
        material: None,
        name: "Terrain".into(),
        transform: Transform::default(),
    });
    scene.objects.push(SceneObject {
        id: 2,
        parent: None,
        mesh: None,
        material: None,
        name: "Wall".into(),
        transform: Transform {
            position: [1.5, 1., 0.],
            ..Default::default()
        },
    });
    let mut collision = CollisionWorld::default();
    collision.sync(
        &scene,
        &[BoxCollider {
            object: 2,
            half_extents: [0.25, 1., 2.],
            trigger: false,
            body: None,
        }],
    )?;
    let skeleton = Skeleton::new(vec![Joint {
        name: "root".into(),
        parent: None,
        rest: JointPose::default(),
    }])?;
    let track = AnimationTrack::new(
        0,
        TrackProperty::Translation,
        Interpolation::Linear,
        vec![
            Keyframe::new(0., [0.; 4]),
            Keyframe::new(1., [2., 0., 0., 0.]),
        ],
    )?;
    let clip =
        AnimationClip::new("walk".into(), 1, vec![track])?.with_events(vec![AnimationEvent {
            time: 0.5,
            name: "step".into(),
        }])?;
    let mut player = AnimationPlayer::default();
    let mut character = Character::new([0.; 3])?;
    let mut steps = 0;
    for _ in 0..24 {
        let (motion, events) = player.advance_with_root_motion(0.0625, &clip, &skeleton, 0)?;
        steps += events.len();
        character.step_with_root_motion(
            &scene,
            Some(&collision),
            motion,
            Rotation::default(),
            false,
            0.0625,
        )?;
        let _pose = player.sample_in_place(&clip, &skeleton, 0)?;
    }
    println!(
        "Position: {:?}, grounded: {}, step events: {steps}",
        character.position, character.grounded
    );
    Ok(())
}
