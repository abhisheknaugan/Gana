use gana_core::{JointPose, Rotation, Skeleton};

type V = [f32; 3];
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn mul(a: V, s: f32) -> V {
    a.map(|v| v * s)
}
fn dot(a: V, b: V) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn length(a: V) -> f32 {
    dot(a, a).sqrt()
}
fn unit(a: V) -> Option<V> {
    let n = length(a);
    (n.is_finite() && n > 1e-7).then(|| mul(a, 1. / n))
}

#[derive(Clone, Copy, Debug)]
pub struct IkResult {
    pub end: V,
    pub target_error: f32,
}

/// A ground contact in skeleton space and the foot's local sole direction.
#[derive(Clone, Copy, Debug)]
pub struct FootPlacement {
    pub contact: V,
    pub normal: V,
    pub sole_up: V,
    pub sole_height: f32,
    pub pole: V,
    pub weight: f32,
}

/// Probe settings for terrain-based foot placement. Pole and sole direction use skeleton and foot space respectively.
#[derive(Clone, Copy, Debug)]
pub struct TerrainFootProbe {
    pub up: f32,
    pub down: f32,
    pub sole_up: V,
    pub sole_height: f32,
    pub pole: V,
    pub weight: f32,
    /// Maximum accepted ground slope in degrees from world up.
    pub max_slope_degrees: f32,
    pub exclude: Option<u64>,
}

/// Probe vertically from the current foot and return a world-space terrain contact.
/// The skeleton-to-world transform must have unit scale.
pub fn probe_foot_contact(
    skeleton: &Skeleton,
    pose: &[JointPose],
    chain: [usize; 3],
    terrain: &crate::TerrainCollision,
    skeleton_world: JointPose,
    probe: TerrainFootProbe,
) -> Result<Option<crate::FootContact>, String> {
    skeleton_world.validate()?;
    if skeleton_world.scale.iter().any(|v| (*v - 1.).abs() > 1e-5)
        || !probe.up.is_finite()
        || !probe.down.is_finite()
        || probe.up < 0.
        || probe.down < 0.
        || !(probe.up + probe.down).is_finite()
        || !probe.sole_height.is_finite()
        || probe.sole_height < 0.
        || !probe.weight.is_finite()
        || !(0. ..=1.).contains(&probe.weight)
        || !(0. ..=90.).contains(&probe.max_slope_degrees)
        || unit(probe.sole_up).is_none()
        || !probe.pole.iter().all(|v| v.is_finite())
    {
        return Err("Invalid terrain foot probe".into());
    }
    let [root, middle, end] = chain;
    let joints = skeleton.joints();
    if root >= joints.len()
        || middle >= joints.len()
        || end >= joints.len()
        || joints[middle].parent != Some(root)
        || joints[end].parent != Some(middle)
    {
        return Err("Invalid two bone chain".into());
    }
    let global = skeleton.global_pose(pose)?;
    let foot = add(
        skeleton_world.translation,
        skeleton_world
            .rotation
            .rotate_vector(global[end].translation),
    );
    let origin = add(foot, [0., probe.up, 0.]);
    let Some(hit) = terrain.raycast(origin, [0., -1., 0.], probe.up + probe.down, probe.exclude)?
    else {
        return Ok(None);
    };
    if hit.normal[1] + 1e-6 < probe.max_slope_degrees.to_radians().cos() {
        return Ok(None);
    }
    Ok(Some(crate::FootContact {
        position: hit.position,
        normal: hit.normal,
    }))
}

/// Probe and immediately place the foot. A miss leaves the pose unchanged.
pub fn place_foot_on_terrain(
    skeleton: &Skeleton,
    pose: &mut [JointPose],
    chain: [usize; 3],
    terrain: &crate::TerrainCollision,
    skeleton_world: JointPose,
    probe: TerrainFootProbe,
) -> Result<Option<IkResult>, String> {
    let Some(hit) = probe_foot_contact(skeleton, pose, chain, terrain, skeleton_world, probe)?
    else {
        return Ok(None);
    };
    let inverse = skeleton_world.rotation.inverse();
    let placement = FootPlacement {
        contact: inverse.rotate_vector(sub(hit.position, skeleton_world.translation)),
        normal: inverse.rotate_vector(hit.normal),
        sole_up: probe.sole_up,
        sole_height: probe.sole_height,
        pole: probe.pole,
        weight: probe.weight,
    };
    place_foot(skeleton, pose, chain, placement).map(Some)
}

/// Place and orient the end joint against a supplied ground contact.
/// The caller supplies contact queries and converts world coordinates to skeleton space.
pub fn place_foot(
    skeleton: &Skeleton,
    pose: &mut [JointPose],
    chain: [usize; 3],
    placement: FootPlacement,
) -> Result<IkResult, String> {
    let FootPlacement {
        contact,
        normal,
        sole_up,
        sole_height,
        pole,
        weight,
    } = placement;
    if !contact.iter().all(|v| v.is_finite()) || !sole_height.is_finite() || sole_height < 0. {
        return Err("Invalid foot contact".into());
    }
    let normal = unit(normal).ok_or("Invalid foot contact normal")?;
    let sole_up = unit(sole_up).ok_or("Invalid foot sole direction")?;
    let target = add(contact, mul(normal, sole_height));
    let [root, middle, end] = chain;
    let mut next = pose.to_vec();
    let result =
        solve_two_bone_weighted(skeleton, &mut next, root, middle, end, target, pole, weight)?;
    if weight > 0. {
        let global = skeleton.global_pose(&next)?;
        let foot_rotation = JointPose::from_affine(global[end])?.rotation;
        let parent_rotation = JointPose::from_affine(global[middle])?.rotation;
        let swing = Rotation::between(foot_rotation.rotate_vector(sole_up), normal)?;
        let local = parent_rotation
            .inverse()
            .compose(swing)
            .compose(parent_rotation)
            .compose(next[end].rotation);
        next[end].rotation = next[end].rotation.slerp(local, weight);
    }
    skeleton.global_pose(&next)?;
    pose.copy_from_slice(&next);
    Ok(result)
}

/// Blend a two-bone solve into the input pose in local rotation space.
/// Weight zero preserves the pose and weight one applies the full solve.
#[allow(clippy::too_many_arguments)]
pub fn solve_two_bone_weighted(
    skeleton: &Skeleton,
    pose: &mut [JointPose],
    root: usize,
    middle: usize,
    end: usize,
    target: V,
    pole: V,
    weight: f32,
) -> Result<IkResult, String> {
    if !weight.is_finite() || !(0. ..=1.).contains(&weight) {
        return Err("Invalid IK weight".into());
    }
    let mut solved = pose.to_vec();
    solve_two_bone(skeleton, &mut solved, root, middle, end, target, pole)?;
    let mut blended = pose.to_vec();
    for index in [root, middle] {
        blended[index].rotation = pose[index].rotation.slerp(solved[index].rotation, weight);
    }
    let end_position = skeleton.global_pose(&blended)?[end].translation;
    let error = length(sub(end_position, target));
    if !error.is_finite() {
        return Err("IK overflow".into());
    }
    pose.copy_from_slice(&blended);
    Ok(IkResult {
        end: end_position,
        target_error: error,
    })
}

/// Solve a direct root, middle and end chain in skeleton space.
/// Chain ancestors must have unit scale. The pole is a point in skeleton space.
pub fn solve_two_bone(
    skeleton: &Skeleton,
    pose: &mut [JointPose],
    root: usize,
    middle: usize,
    end: usize,
    target: V,
    pole: V,
) -> Result<IkResult, String> {
    let joints = skeleton.joints();
    if pose.len() != joints.len()
        || end >= joints.len()
        || middle >= joints.len()
        || root >= joints.len()
        || joints[middle].parent != Some(root)
        || joints[end].parent != Some(middle)
        || !target.iter().chain(&pole).all(|v| v.is_finite())
    {
        return Err("Invalid two bone chain".into());
    }
    let mut cursor = Some(end);
    while let Some(i) = cursor {
        if pose[i].scale.iter().any(|v| (*v - 1.).abs() > 1e-5) {
            return Err("Two bone IK requires unit scale on chain".into());
        }
        cursor = joints[i].parent;
    }
    let global = skeleton.global_pose(pose)?;
    let a = global[root].translation;
    let b = global[middle].translation;
    let c = global[end].translation;
    let l1 = length(sub(b, a));
    let l2 = length(sub(c, b));
    if !l1.is_finite() || !l2.is_finite() || l1 < 1e-6 || l2 < 1e-6 {
        return Err("Two bone chain has a zero length bone".into());
    }
    let direction = unit(sub(target, a))
        .or_else(|| unit(sub(c, a)))
        .or_else(|| unit(sub(b, a)))
        .ok_or("Invalid chain direction")?;
    let epsilon = (l1.min(l2) * 1e-5).max(1e-7);
    let distance = length(sub(target, a)).clamp((l1 - l2).abs() + epsilon, l1 + l2 - epsilon);
    let projected = |v: V| sub(v, mul(direction, dot(v, direction)));
    let mut plane = unit(projected(sub(pole, a))).or_else(|| unit(projected(sub(b, a))));
    if plane.is_none() {
        let axis = (0..3)
            .min_by(|&i, &j| direction[i].abs().total_cmp(&direction[j].abs()))
            .unwrap();
        let mut helper = [0.; 3];
        helper[axis] = 1.;
        plane = unit(projected(helper));
    }
    let x = (l1 * l1 - l2 * l2 + distance * distance) / (2. * distance);
    let y = (l1 * l1 - x * x).max(0.).sqrt();
    let elbow = add(
        a,
        add(mul(direction, x), mul(plane.ok_or("Invalid pole")?, y)),
    );
    let goal = add(a, mul(direction, distance));
    let parent_rotation =
        |index: usize, transforms: &[gana_core::Affine]| -> Result<Rotation, String> {
            match joints[index].parent {
                Some(p) => Ok(JointPose::from_affine(transforms[p])?.rotation),
                None => Ok(Rotation::default()),
            }
        };
    let mut next = pose.to_vec();
    let parent = parent_rotation(root, &global)?;
    let swing = Rotation::between(sub(b, a), sub(elbow, a))?;
    next[root].rotation = parent
        .inverse()
        .compose(swing)
        .compose(parent)
        .compose(next[root].rotation);
    let global = skeleton.global_pose(&next)?;
    let b = global[middle].translation;
    let c = global[end].translation;
    let parent = parent_rotation(middle, &global)?;
    let swing = Rotation::between(sub(c, b), sub(goal, b))?;
    next[middle].rotation = parent
        .inverse()
        .compose(swing)
        .compose(parent)
        .compose(next[middle].rotation);
    let end_position = skeleton.global_pose(&next)?[end].translation;
    let error = length(sub(end_position, target));
    if !error.is_finite() {
        return Err("IK overflow".into());
    }
    pose.copy_from_slice(&next);
    Ok(IkResult {
        end: end_position,
        target_error: error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::Joint;
    fn chain() -> Skeleton {
        Skeleton::new(
            (0_usize..3)
                .map(|i| Joint {
                    name: i.to_string(),
                    parent: i.checked_sub(1),
                    rest: JointPose {
                        translation: if i == 0 { [0.; 3] } else { [1., 0., 0.] },
                        ..Default::default()
                    },
                })
                .collect(),
        )
        .unwrap()
    }
    #[test]
    fn reaches_target_with_pole_and_clamps_unreachable() {
        let s = chain();
        let mut pose = s.rest_pose();
        let result = solve_two_bone(&s, &mut pose, 0, 1, 2, [1., 1., 0.], [0., 1., 0.]).unwrap();
        assert!(result.target_error < 1e-4);
        let result = solve_two_bone(&s, &mut pose, 0, 1, 2, [4., 0., 0.], [0., 1., 0.]).unwrap();
        assert!((result.target_error - 2.).abs() < 1e-4);
    }
    #[test]
    fn invalid_chain_leaves_pose_unchanged() {
        let s = chain();
        let mut p = s.rest_pose();
        let before = p.clone();
        assert!(solve_two_bone(&s, &mut p, 0, 2, 1, [1.; 3], [0.; 3]).is_err());
        assert_eq!(p, before);
    }
    #[test]
    fn weighted_solve_preserves_endpoints_and_rejects_invalid_weights() {
        let skeleton = chain();
        let rest = skeleton.rest_pose();
        let target = [1., 1., 0.];
        let pole = [0., 1., 0.];
        let mut full = rest.clone();
        solve_two_bone(&skeleton, &mut full, 0, 1, 2, target, pole).unwrap();
        let mut weighted = rest.clone();
        solve_two_bone_weighted(&skeleton, &mut weighted, 0, 1, 2, target, pole, 0.).unwrap();
        assert_eq!(weighted, rest);
        let result =
            solve_two_bone_weighted(&skeleton, &mut weighted, 0, 1, 2, target, pole, 0.5).unwrap();
        assert!(result.target_error < 1. && result.target_error > 0.);
        weighted = rest.clone();
        solve_two_bone_weighted(&skeleton, &mut weighted, 0, 1, 2, target, pole, 1.).unwrap();
        for i in 0..3 {
            assert!(
                length(sub(
                    skeleton.global_pose(&weighted).unwrap()[i].translation,
                    skeleton.global_pose(&full).unwrap()[i].translation
                )) < 1e-5
            );
        }
        let before = weighted.clone();
        assert!(
            solve_two_bone_weighted(&skeleton, &mut weighted, 0, 1, 2, target, pole, f32::NAN)
                .is_err()
        );
        assert_eq!(weighted, before);
    }
    #[test]
    fn foot_placement_aligns_sole_to_slope_and_is_atomic() {
        let skeleton = chain();
        let rest = skeleton.rest_pose();
        let mut pose = rest.clone();
        let placement = FootPlacement {
            contact: [1., 1., 0.],
            normal: [0., 1., 1.],
            sole_up: [0., 1., 0.],
            sole_height: 0.,
            pole: [0., 1., 0.],
            weight: 1.,
        };
        let result = place_foot(&skeleton, &mut pose, [0, 1, 2], placement).unwrap();
        assert!(result.target_error < 1e-4);
        let rotation = JointPose::from_affine(skeleton.global_pose(&pose).unwrap()[2])
            .unwrap()
            .rotation;
        assert!(
            length(sub(
                rotation.rotate_vector(placement.sole_up),
                unit(placement.normal).unwrap()
            )) < 1e-5
        );
        let before = pose.clone();
        assert!(place_foot(
            &skeleton,
            &mut pose,
            [0, 1, 2],
            FootPlacement {
                normal: [0.; 3],
                ..placement
            }
        )
        .is_err());
        assert_eq!(pose, before);
        pose = rest.clone();
        place_foot(
            &skeleton,
            &mut pose,
            [0, 1, 2],
            FootPlacement {
                weight: 0.,
                ..placement
            },
        )
        .unwrap();
        assert_eq!(pose, rest);
    }
    #[test]
    fn terrain_foot_probe_converts_world_space_and_preserves_misses() {
        use gana_core::{HeightField, MeshAsset, Scene, SceneObject, TerrainAsset};
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Ground".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ground".into(),
            transform: Default::default(),
        });
        let terrain = crate::TerrainCollision::new(&scene).unwrap();
        let skeleton = chain();
        let mut pose = skeleton.rest_pose();
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let world = JointPose {
            translation: [0., -1., 0.],
            rotation: Rotation::from_xyzw([0., 0., half, half]).unwrap(),
            ..Default::default()
        };
        let probe = TerrainFootProbe {
            up: 0.2,
            down: 2.,
            sole_up: [0., 1., 0.],
            sole_height: 0.,
            pole: [0., 1., 0.],
            weight: 1.,
            max_slope_degrees: 45.,
            exclude: None,
        };
        let rest = pose.clone();
        let contact = probe_foot_contact(&skeleton, &pose, [0, 1, 2], &terrain, world, probe)
            .unwrap()
            .unwrap();
        assert!(contact.position[1].abs() < 1e-5);
        assert!(contact.normal[1] > 0.999);
        assert_eq!(pose, rest);
        let mut lock = crate::FootLock::new(crate::FootLockSettings {
            blend_in_seconds: 0.,
            blend_out_seconds: 0.2,
        })
        .unwrap();
        lock.update(0.1, true, Some(contact)).unwrap();
        let moved_world = JointPose {
            translation: add(world.translation, [0.1, 0., 0.]),
            ..world
        };
        let result = lock
            .apply(
                &skeleton,
                &mut pose,
                moved_world,
                crate::FootLockRig {
                    chain: [0, 1, 2],
                    sole_up: probe.sole_up,
                    sole_height: probe.sole_height,
                    pole: probe.pole,
                },
            )
            .unwrap()
            .unwrap();
        let locked_world = add(
            moved_world.translation,
            moved_world.rotation.rotate_vector(result.end),
        );
        assert!(length(sub(locked_world, contact.position)) < 1e-4);
        pose = rest.clone();
        assert!(place_foot_on_terrain(
            &skeleton,
            &mut pose,
            [0, 1, 2],
            &terrain,
            world,
            TerrainFootProbe {
                exclude: Some(1),
                ..probe
            }
        )
        .unwrap()
        .is_none());
        assert_eq!(pose, rest);
        let result = place_foot_on_terrain(&skeleton, &mut pose, [0, 1, 2], &terrain, world, probe)
            .unwrap()
            .unwrap();
        assert!(result.target_error < 1e-4);
        let world_foot = add(world.translation, world.rotation.rotate_vector(result.end));
        assert!(world_foot[1].abs() < 1e-4);
        scene.objects[0].transform.rotation = [0., 0., 30.];
        let slope = crate::TerrainCollision::new(&scene).unwrap();
        pose = rest.clone();
        assert!(place_foot_on_terrain(
            &skeleton,
            &mut pose,
            [0, 1, 2],
            &slope,
            world,
            TerrainFootProbe {
                max_slope_degrees: 10.,
                ..probe
            }
        )
        .unwrap()
        .is_none());
        assert_eq!(pose, rest);
        assert!(
            place_foot_on_terrain(&skeleton, &mut pose, [0, 1, 2], &slope, world, probe)
                .unwrap()
                .is_some()
        );
        assert!(place_foot_on_terrain(
            &skeleton,
            &mut pose,
            [0, 1, 2],
            &slope,
            world,
            TerrainFootProbe {
                max_slope_degrees: f32::NAN,
                ..probe
            }
        )
        .is_err());
    }
}
