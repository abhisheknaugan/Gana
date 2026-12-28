//! Origin shifts for cached collision geometry.
use crate::{BoxDynamics, Character, CollisionWorld, MeshCollision, TerrainCollision};
use gana_core::{Affine, Scene, WorldOrigin};

/// Convert an authored world snapshot to the local frame used by a streamed session.
/// The catalog and source cells remain in world coordinates.
pub fn localize_streamed_scene(scene: &Scene, origin: WorldOrigin) -> Result<Scene, String> {
    let position = origin.position();
    if position == [0.; 3] {
        return Ok(scene.clone());
    }
    let delta = position.map(|v| v as f32);
    if (0..3).any(|i| f64::from(delta[i]) != position[i]) {
        return Err("World origin is not representable in authored coordinates".into());
    }
    let timeline = scene
        .cinematic_timeline
        .as_deref()
        .map(crate::CinematicTimeline::decode)
        .transpose()?
        .map(|t| t.shifted_origin(delta))
        .transpose()?;
    shift_scene(scene, delta, timeline.as_ref())
}

pub(crate) fn shift_scene(
    scene: &Scene,
    delta: [f32; 3],
    timeline: Option<&crate::CinematicTimeline>,
) -> Result<Scene, String> {
    let mut scene = scene.clone();
    if let Some(timeline) = timeline {
        scene.cinematic_timeline = Some(timeline.encode()?);
    }
    for object in &mut scene.objects {
        if object.parent.is_none() {
            object.transform.position = shifted_position(object.transform.position, delta)?;
        }
    }
    if let Some(start) = &mut scene.player_start {
        start.position = shifted_position(start.position, delta)?;
        start.validate()?;
    }
    if let Some(camera) = &mut scene.scene_camera {
        camera.position = shifted_position(camera.position, delta)?;
        camera.validate()?;
    }
    if let Some(probe) = &mut scene.reflection_probe {
        probe.center = shifted_position(probe.center, delta)?;
        probe.validate()?;
    }
    for light in &mut scene.point_lights {
        light.position = shifted_position(light.position, delta)?;
        light.validate()?;
    }
    for light in &mut scene.spot_lights {
        light.point.position = shifted_position(light.point.position, delta)?;
        light.validate()?;
    }
    scene.world_transforms()?;
    Ok(scene)
}

pub(crate) fn shifted_position(position: [f32; 3], delta: [f32; 3]) -> Result<[f32; 3], String> {
    let shifted = std::array::from_fn(|i| position[i] - delta[i]);
    if !shifted.iter().all(|v| v.is_finite()) {
        return Err("Spatial position shift overflowed".into());
    }
    Ok(shifted)
}

/// Shift positions used by systems that enforce a one-billion-unit local range.
pub(crate) fn shifted_bounded_position(
    position: [f32; 3],
    delta: [f32; 3],
) -> Result<[f32; 3], String> {
    let shifted = shifted_position(position, delta)?;
    if shifted.iter().any(|v| v.abs() > 1e9) {
        return Err("Shifted spatial position exceeds the local range".into());
    }
    Ok(shifted)
}

pub(crate) fn shifted_transform(
    world: Affine,
    delta: [f32; 3],
) -> Result<(Affine, Affine), String> {
    let shifted = Affine {
        translation: std::array::from_fn(|i| world.translation[i] - delta[i]),
        ..world
    };
    let inverse = shifted
        .inverse()
        .ok_or("Invalid shifted spatial transform")?;
    Ok((shifted, inverse))
}

pub(crate) fn shifted_bounds(
    bounds: [[f32; 3]; 2],
    delta: [f32; 3],
) -> Result<[[f32; 3]; 2], String> {
    let shifted = bounds.map(|p| std::array::from_fn(|i| p[i] - delta[i]));
    if !shifted.iter().flatten().all(|v| v.is_finite()) {
        return Err("Spatial bounds shift overflowed".into());
    }
    Ok(shifted)
}

/// Rebase the three collision caches and their frame atomically. Other session
/// state, including the authored scene and character, remains in its old frame.
pub fn rebase_collision_caches(
    origin: &mut WorldOrigin,
    observer: [f64; 3],
    boxes: &mut CollisionWorld,
    meshes: &mut MeshCollision,
    terrain: &mut TerrainCollision,
) -> Result<Option<[f32; 3]>, String> {
    let mut next_origin = *origin;
    let Some(delta) = next_origin.rebase_exact(observer)? else {
        return Ok(None);
    };
    let mut next_boxes = boxes.clone();
    let mut next_meshes = meshes.clone();
    next_boxes.shift_origin(delta)?;
    next_meshes.shift_origin(delta)?;
    terrain.shift_origin(delta)?;
    *boxes = next_boxes;
    *meshes = next_meshes;
    *origin = next_origin;
    Ok(Some(delta))
}

/// Rebase collision caches, dynamic boxes and a character together. The caller
/// still owns scene transforms, interpolation history and other runtime state.
pub fn rebase_physics_state(
    origin: &mut WorldOrigin,
    observer: [f64; 3],
    boxes: &mut CollisionWorld,
    meshes: &mut MeshCollision,
    terrain: &mut TerrainCollision,
    dynamics: &mut BoxDynamics,
    character: &mut Character,
) -> Result<Option<[f32; 3]>, String> {
    let mut next_origin = *origin;
    let Some(delta) = next_origin.rebase_exact(observer)? else {
        return Ok(None);
    };
    let mut next_dynamics = dynamics.clone();
    let mut next_character = character.clone();
    next_dynamics.shift_origin(delta)?;
    next_character.shift_origin(delta)?;
    rebase_collision_caches(origin, observer, boxes, meshes, terrain)?;
    *dynamics = next_dynamics;
    *character = next_character;
    Ok(Some(delta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DynamicBox;

    #[test]
    fn physics_rebase_preserves_motion_and_rejects_invalid_bodies_atomically() {
        let mut origin = WorldOrigin::new(1024., 2048.).unwrap();
        let mut boxes = CollisionWorld::default();
        let mut meshes = MeshCollision::default();
        let mut terrain = TerrainCollision::default();
        let mut dynamics = BoxDynamics::default();
        let body = DynamicBox {
            id: 1,
            position: [10., 5., 0.],
            velocity: [2., 0., 0.],
            half_extents: [0.5; 3],
            mass: 1.,
            restitution: 0.,
            friction: 0.5,
        };
        dynamics.insert(body).unwrap();
        let mut character = Character::new([3., 2., 1.]).unwrap();
        character.vertical_velocity = -4.;
        character.grounded = true;
        let shift = rebase_physics_state(
            &mut origin,
            [5000., 0., 0.],
            &mut boxes,
            &mut meshes,
            &mut terrain,
            &mut dynamics,
            &mut character,
        )
        .unwrap()
        .unwrap();
        assert_eq!(dynamics.body(1).unwrap().velocity, body.velocity);
        assert_eq!(
            origin.to_world(dynamics.body(1).unwrap().position).unwrap(),
            body.position.map(f64::from)
        );
        assert_eq!(origin.to_world(character.position).unwrap(), [3., 2., 1.]);
        assert_eq!(character.vertical_velocity, -4.);
        assert!(character.grounded);
        assert_eq!(shift, [5120., 0., 0.]);

        let mut bad = BoxDynamics::default();
        bad.insert(DynamicBox {
            position: [-999_999., 0., 0.],
            ..body
        })
        .unwrap();
        let before_origin = origin;
        let before_character = character.clone();
        let before_body = *bad.body(1).unwrap();
        assert!(rebase_physics_state(
            &mut origin,
            [10_000., 0., 0.],
            &mut boxes,
            &mut meshes,
            &mut terrain,
            &mut bad,
            &mut character
        )
        .is_err());
        assert_eq!(origin, before_origin);
        assert_eq!(character, before_character);
        assert_eq!(*bad.body(1).unwrap(), before_body);
    }
}
