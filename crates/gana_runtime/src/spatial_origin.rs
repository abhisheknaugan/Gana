//! Origin shifts for cached collision geometry.
use crate::{CollisionWorld, MeshCollision, TerrainCollision};
use gana_core::{Affine, WorldOrigin};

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
