use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset, Transform};
use gana_runtime::{Action, Character, FixedClock, InputMap};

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
    let mut clock = FixedClock::new(60., 8)?;
    let mut input = InputMap::default();
    input.bind(1, Action::Right);
    input.bind(2, Action::Jump);
    let mut character = Character::new([0., 1., 0.])?;
    for frame in 0..180 {
        input.set_key(1, frame >= 60);
        input.set_key(2, frame == 70);
        let plan = clock.advance(1. / 60.)?;
        for _ in 0..plan.steps {
            character.step(&scene, input.tick(), plan.step_seconds as f32)?;
        }
    }
    println!(
        "Position: {:?}, grounded: {}",
        character.position, character.grounded
    );
    Ok(())
}
