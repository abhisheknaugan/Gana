use crate::collision::{box_triangle_overlap, closest_triangle, sweep_box_triangle};

/// A bounded contact patch between an oriented rigid box and one static surface object.
/// The normal points toward the box and points lie on the terrain surface.
#[derive(Clone, Debug, PartialEq)]
pub struct RigidSurfaceContact {
    pub object: u64,
    pub normal: [f32; 3],
    pub penetration: f32,
    pub points: Vec<[f32; 3]>,
}

/// First contact for a translating rigid box with fixed orientation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidSurfaceSweepHit {
    pub object: u64,
    pub distance: f32,
    pub center: [f32; 3],
    pub normal: [f32; 3],
    pub point: [f32; 3],
}

/// Compatibility names for heightfield queries.
pub type RigidTerrainContact = RigidSurfaceContact;
pub type RigidTerrainSweepHit = RigidSurfaceSweepHit;

type TriangleVisitor<'a> = &'a mut dyn FnMut(u64, [[f32; 3]; 3]);

// Clip a triangle in box-local coordinates to the six box planes.
fn clipped_box_triangle(triangle: [[f32; 3]; 3], half: [f32; 3]) -> Vec<[f32; 3]> {
    let mut polygon = triangle.to_vec();
    for axis in 0..3 {
        for sign in [-1., 1.] {
            let input = std::mem::take(&mut polygon);
            if input.is_empty() {
                return polygon;
            }
            let limit = half[axis] + 1e-5;
            let mut a = *input.last().unwrap();
            let mut da = sign * a[axis] - limit;
            for b in input {
                let db = sign * b[axis] - limit;
                if (da <= 0.) != (db <= 0.) {
                    let t = da / (da - db);
                    polygon.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
                }
                if db <= 0. {
                    polygon.push(b);
                }
                a = b;
                da = db;
            }
        }
    }
    polygon
}

pub(crate) fn rigid_surface_sweep(
    body: &crate::RigidBox,
    direction: [f32; 3],
    max: f32,
    mut visit: impl FnMut([f32; 3], [f32; 3], [f32; 3], TriangleVisitor<'_>) -> Result<(), String>,
) -> Result<Option<RigidSurfaceSweepHit>, String> {
    let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !length.is_finite() || length < 1e-8 || !max.is_finite() || max < 0. {
        return Err("Invalid rigid surface sweep".into());
    }
    let direction = direction.map(|v| v / length);
    let center = body.position();
    let end = std::array::from_fn(|i| center[i] + direction[i] * max);
    if !end.iter().all(|v| v.is_finite()) {
        return Err("Rigid surface sweep overflow".into());
    }
    let rotation = body.rotation();
    let inverse = rotation.inverse();
    let local_direction = inverse.rotate_vector(direction);
    let half = body.half_extents();
    let (min, max_bounds) = body.bounds();
    let bounds_half = std::array::from_fn(|i| (max_bounds[i] - center[i]).max(center[i] - min[i]));
    let mut best: Option<RigidSurfaceSweepHit> = None;
    let mut best_witness_error = f32::INFINITY;
    visit(center, bounds_half, end, &mut |object, triangle| {
        let local =
            triangle.map(|p| inverse.rotate_vector(std::array::from_fn(|i| p[i] - center[i])));
        if let Some((distance, normal)) = sweep_box_triangle(
            [0.; 3],
            half,
            local_direction,
            local,
            best.map_or(max, |h| h.distance),
        ) {
            let local_center = local_direction.map(|v| v * distance);
            let support = std::array::from_fn(|i| {
                local_center[i]
                    - if normal[i] > 1e-5 {
                        half[i]
                    } else if normal[i] < -1e-5 {
                        -half[i]
                    } else {
                        0.
                    }
            });
            let witness = closest_triangle(support, local);
            let witness_error = (0..3)
                .map(|i| (witness[i] - support[i]).powi(2))
                .sum::<f32>();
            if best.is_some_and(|h| {
                distance > h.distance
                    || (distance == h.distance
                        && (object > h.object
                            || (object == h.object && witness_error >= best_witness_error)))
            }) {
                return;
            }
            best_witness_error = witness_error;
            let point = rotation.rotate_vector(witness);
            best = Some(RigidSurfaceSweepHit {
                object,
                distance,
                normal: rotation.rotate_vector(normal),
                center: std::array::from_fn(|i| center[i] + direction[i] * distance),
                point: std::array::from_fn(|i| center[i] + point[i]),
            });
        }
    })?;
    Ok(best)
}

pub(crate) fn rigid_surface_contacts(
    body: &crate::RigidBox,
    mut visit: impl FnMut([f32; 3], [f32; 3], [f32; 3], TriangleVisitor<'_>) -> Result<(), String>,
) -> Result<Vec<RigidSurfaceContact>, String> {
    let center = body.position();
    let rotation = body.rotation();
    let inverse = rotation.inverse();
    let half = body.half_extents();
    let (min, max) = body.bounds();
    let bounds_half = std::array::from_fn(|i| (max[i] - center[i]).max(center[i] - min[i]));
    let mut patches = std::collections::BTreeMap::<u64, Vec<(f32, [f32; 3], Vec<[f32; 3]>)>>::new();
    let mut count = 0usize;
    visit(center, bounds_half, center, &mut |object, triangle| {
        let local =
            triangle.map(|p| inverse.rotate_vector(std::array::from_fn(|i| p[i] - center[i])));
        if let Some((depth, normal)) = box_triangle_overlap([0.; 3], half, local) {
            count += 1;
            if count > 4096 {
                return;
            }
            let points = clipped_box_triangle(local, half)
                .into_iter()
                .map(|p| {
                    let p = rotation.rotate_vector(p);
                    std::array::from_fn(|i| p[i] + center[i])
                })
                .collect();
            patches.entry(object).or_default().push((
                depth,
                rotation.rotate_vector(normal),
                points,
            ));
        }
    })?;
    if count > 4096 {
        return Err("Rigid surface contact triangle budget exceeded".into());
    }
    let mut result = Vec::new();
    for (object, patch) in patches {
        let (depth, normal, _) = patch.iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        let mut candidates = Vec::<[f32; 3]>::new();
        for (_, n, points) in &patch {
            if (0..3).map(|i| n[i] * normal[i]).sum::<f32>() < 0.95 {
                continue;
            }
            candidates.extend(points.iter().copied());
        }
        let mut points = Vec::<[f32; 3]>::new();
        while !candidates.is_empty() && points.len() < 4 {
            let index = (0..candidates.len())
                .max_by(|&a, &b| {
                    let distance = |p: [f32; 3]| -> f32 {
                        if points.is_empty() {
                            (0..3).map(|i| (p[i] - center[i]).powi(2)).sum()
                        } else {
                            points
                                .iter()
                                .map(|q| (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>())
                                .fold(f32::INFINITY, f32::min)
                        }
                    };
                    distance(candidates[a])
                        .total_cmp(&distance(candidates[b]))
                        .then(b.cmp(&a))
                })
                .unwrap();
            let candidate = candidates.swap_remove(index);
            if points
                .iter()
                .any(|q| (0..3).map(|i| (candidate[i] - q[i]).powi(2)).sum::<f32>() < 1e-8)
            {
                break;
            }
            points.push(candidate);
        }
        if !points.is_empty() {
            result.push(RigidSurfaceContact {
                object,
                normal: *normal,
                penetration: *depth,
                points,
            });
        }
    }
    Ok(result)
}
