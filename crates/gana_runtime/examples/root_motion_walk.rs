use gana_core::{
    AnimationClip, AnimationEvent, AnimationTrack, HeightField, Interpolation, Joint, JointPose,
    Keyframe, MeshAsset, Rotation, Scene, SceneObject, Skeleton, TerrainAsset, TrackProperty,
    Transform,
};
use gana_runtime::{
    AnimatedCharacter, AnimationMachine, AnimationState, BoxCollider, Character, CollisionWorld,
    PlaybackMode,
};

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
    let machine = AnimationMachine::new(
        vec![clip],
        vec![AnimationState {
            name: "walk".into(),
            clip: 0,
            speed: 1.,
            mode: PlaybackMode::Loop,
        }],
        vec![],
        0,
    )?;
    let mut actor = AnimatedCharacter::new(
        machine,
        skeleton,
        0,
        Character::new([0.; 3])?,
        Rotation::default(),
    )?;
    let mut steps = 0;
    for _ in 0..24 {
        let frame = actor.step(&scene, Some(&collision), false, 0.0625)?;
        steps += frame.events.len();
        let _pose = frame.pose;
    }
    println!(
        "Position: {:?}, grounded: {}, step events: {steps}",
        actor.character.position, actor.character.grounded
    );
    Ok(())
}
