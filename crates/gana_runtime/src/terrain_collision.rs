use crate::collision::{
    box_triangle_overlap, closest_triangle, sphere_triangle_overlap, sweep_box_triangle,
    sweep_triangle, unit,
};
use crate::SphereCastHit;
use gana_core::{Affine, HeightField, Scene};

struct Terrain {
    object: u64,
    field: HeightField,
    world: Affine,
    inverse: Affine,
    normal: Affine,
    bounds: [[f32; 3]; 2],
}

/// Cached static terrain transforms for physics queries.
#[derive(Default)]
pub struct TerrainCollision {
    terrain: Vec<Terrain>,
}

/// A bounded contact patch between an oriented rigid box and one terrain object.
/// The normal points toward the box and points lie on the terrain surface.
#[derive(Clone, Debug, PartialEq)]
pub struct RigidTerrainContact {
    pub object: u64,
    pub normal: [f32; 3],
    pub penetration: f32,
    pub points: Vec<[f32; 3]>,
}

/// First contact for a translating rigid box with fixed orientation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidTerrainSweepHit {
    pub object: u64,
    pub distance: f32,
    pub center: [f32; 3],
    pub normal: [f32; 3],
    pub point: [f32; 3],
}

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

impl TerrainCollision {
    /// Sweep an oriented box through heightfield triangles without rotating it.
    /// Initial overlaps are reported only when moving into the contact surface.
    pub fn sweep_rigid_box(
        &self,
        body: &crate::RigidBox,
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<RigidTerrainSweepHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !length.is_finite() || length < 1e-8 || !max.is_finite() || max < 0. {
            return Err("Invalid rigid terrain sweep".into());
        }
        let direction = direction.map(|v| v / length);
        let center = body.position();
        let end = std::array::from_fn(|i| center[i] + direction[i] * max);
        if !end.iter().all(|v| v.is_finite()) {
            return Err("Rigid terrain sweep overflow".into());
        }
        let rotation = body.rotation();
        let inverse = rotation.inverse();
        let local_direction = inverse.rotate_vector(direction);
        let half = body.half_extents();
        let (min, max_bounds) = body.bounds();
        let bounds_half =
            std::array::from_fn(|i| (max_bounds[i] - center[i]).max(center[i] - min[i]));
        let mut best: Option<RigidTerrainSweepHit> = None;
        let mut best_witness_error = f32::INFINITY;
        self.visit_box_triangles(center, bounds_half, end, exclude, |object, triangle| {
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
                best = Some(RigidTerrainSweepHit {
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
    /// Query rotated boxes against actual heightfield triangles. Contacts are
    /// grouped by terrain and reduced to at most four spread-out points.
    pub fn rigid_box_contacts(
        &self,
        body: &crate::RigidBox,
        exclude: Option<u64>,
    ) -> Result<Vec<RigidTerrainContact>, String> {
        let center = body.position();
        let rotation = body.rotation();
        let inverse = rotation.inverse();
        let half = body.half_extents();
        let (min, max) = body.bounds();
        let bounds_half = std::array::from_fn(|i| (max[i] - center[i]).max(center[i] - min[i]));
        let mut patches =
            std::collections::BTreeMap::<u64, Vec<(f32, [f32; 3], Vec<[f32; 3]>)>>::new();
        let mut count = 0usize;
        self.visit_box_triangles(center, bounds_half, center, exclude, |object, triangle| {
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
            return Err("Rigid terrain contact triangle budget exceeded".into());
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
                result.push(RigidTerrainContact {
                    object,
                    normal: *normal,
                    penetration: *depth,
                    points,
                });
            }
        }
        Ok(result)
    }
    /// Shift terrain transforms and bounds while retaining heightfield storage.
    pub fn shift_origin(&mut self, delta: [f32; 3]) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid terrain origin shift".into());
        }
        let shifted = self
            .terrain
            .iter()
            .map(|terrain| {
                let (world, inverse) =
                    crate::spatial_origin::shifted_transform(terrain.world, delta)?;
                let bounds = crate::spatial_origin::shifted_bounds(terrain.bounds, delta)?;
                Ok((world, inverse, bounds))
            })
            .collect::<Result<Vec<_>, String>>()?;
        for (terrain, (world, inverse, bounds)) in self.terrain.iter_mut().zip(shifted) {
            terrain.world = world;
            terrain.inverse = inverse;
            terrain.bounds = bounds;
        }
        Ok(())
    }

    /// Sweep a world-axis-aligned box against the actual transformed terrain triangles.
    /// Initial overlap is reported only for motion into the shallowest contact axis.
    pub fn cast_box(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<crate::BoxCastHit>, String> {
        self.cast_box_impl(center, half, direction, max, exclude, None)
    }

    /// Return the first box contact per terrain object in distance and ID order.
    pub fn cast_box_all(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxCastHit>, String> {
        let mut hits = std::collections::BTreeMap::new();
        self.cast_box_impl(center, half, direction, max, exclude, Some(&mut hits))?;
        let mut hits: Vec<_> = hits.into_values().collect();
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_box_impl(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut std::collections::BTreeMap<u64, crate::BoxCastHit>>,
    ) -> Result<Option<crate::BoxCastHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !center.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid terrain box cast".into());
        }
        let direction = direction.map(|v| v / length);
        let end: [f32; 3] = std::array::from_fn(|i| center[i] + direction[i] * max);
        if !end.iter().all(|v| v.is_finite()) {
            return Err("Terrain box cast bounds overflow".into());
        }
        let mut best: Option<crate::BoxCastHit> = None;
        self.visit_box_triangles(center, half, end, exclude, |object, triangle| {
            let previous = hits
                .as_deref()
                .and_then(|map| map.get(&object).copied())
                .or(best);
            if let Some((distance, normal)) = sweep_box_triangle(
                center,
                half,
                direction,
                triangle,
                previous.map_or(max, |h| h.distance),
            ) {
                if previous.is_none_or(|h| (distance, object) < (h.distance, h.object)) {
                    let hit = crate::BoxCastHit {
                        object,
                        distance,
                        normal,
                        center: std::array::from_fn(|i| center[i] + direction[i] * distance),
                    };
                    if let Some(hits) = hits.as_deref_mut() {
                        hits.insert(object, hit);
                    } else {
                        best = Some(hit);
                    }
                }
            }
        })?;
        Ok(best)
    }

    /// Deepest intersecting triangle surface for a world-aligned box.
    pub fn overlap_box(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        exclude: Option<u64>,
    ) -> Result<Option<crate::BoxOverlap>, String> {
        self.overlap_box_impl(center, half, exclude, None)
    }

    /// Return the deepest overlap per terrain object, deepest first.
    pub fn overlap_box_all(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        exclude: Option<u64>,
    ) -> Result<Vec<crate::BoxOverlap>, String> {
        let mut hits = std::collections::BTreeMap::new();
        self.overlap_box_impl(center, half, exclude, Some(&mut hits))?;
        let mut hits: Vec<_> = hits.into_values().collect();
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    fn overlap_box_impl(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        exclude: Option<u64>,
        mut hits: Option<&mut std::collections::BTreeMap<u64, crate::BoxOverlap>>,
    ) -> Result<Option<crate::BoxOverlap>, String> {
        if !center.iter().all(|v| v.is_finite())
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid terrain box overlap".into());
        }
        let mut best: Option<crate::BoxOverlap> = None;
        self.visit_box_triangles(center, half, center, exclude, |object, triangle| {
            if let Some((depth, normal)) = box_triangle_overlap(center, half, triangle) {
                let previous = hits
                    .as_deref()
                    .and_then(|map| map.get(&object).copied())
                    .or(best);
                if previous
                    .is_none_or(|h| depth > h.depth || (depth == h.depth && object < h.object))
                {
                    let hit = crate::BoxOverlap {
                        object,
                        depth,
                        normal,
                    };
                    if let Some(hits) = hits.as_deref_mut() {
                        hits.insert(object, hit);
                    } else {
                        best = Some(hit);
                    }
                }
            }
        })?;
        Ok(best)
    }

    /// Return the deepest sphere overlap per terrain object, deepest first.
    pub fn overlap_sphere_all(
        &self,
        center: [f32; 3],
        radius: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::SphereOverlap>, String> {
        if !center.iter().all(|v| v.is_finite()) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid terrain sphere overlap".into());
        }
        let mut hits = std::collections::BTreeMap::<u64, crate::SphereOverlap>::new();
        self.visit_box_triangles(center, [radius; 3], center, exclude, |object, triangle| {
            if let Some((depth, position, normal)) =
                sphere_triangle_overlap(center, radius, triangle)
            {
                if hits.get(&object).is_none_or(|hit| depth > hit.depth) {
                    hits.insert(
                        object,
                        crate::SphereOverlap {
                            object,
                            position,
                            normal,
                            depth,
                        },
                    );
                }
            }
        })?;
        let mut hits: Vec<_> = hits.into_values().collect();
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    fn visit_box_triangles(
        &self,
        center: [f32; 3],
        half: [f32; 3],
        end: [f32; 3],
        exclude: Option<u64>,
        mut visit: impl FnMut(u64, [[f32; 3]; 3]),
    ) -> Result<(), String> {
        for t in &self.terrain {
            if exclude == Some(t.object)
                || (0..3).any(|i| {
                    center[i].min(end[i]) - half[i] > t.bounds[1][i]
                        || center[i].max(end[i]) + half[i] < t.bounds[0][i]
                })
            {
                continue;
            }
            let a = t.inverse.point(center);
            let b = t.inverse.point(end);
            let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|v| t.inverse.vector(v));
            // Project the world-aligned box into the terrain's local axes.
            let expansion: [f32; 3] =
                std::array::from_fn(|i| (0..3).map(|k| axes[k][i].abs() * half[k]).sum());
            if !a.iter().chain(&b).chain(&expansion).all(|v| v.is_finite()) {
                return Err("Terrain box cast transform overflow".into());
            }
            let (width, depth, spacing) = t.field.dimensions();
            let range = |from: f32, to: f32, pad: f32, count: usize| {
                let offset = (count - 1) as f32 * 0.5;
                let low = (from.min(to) - pad) / spacing + offset;
                let high = (from.max(to) + pad) / spacing + offset;
                let first = (low.floor() as isize)
                    .saturating_sub(1)
                    .clamp(0, count as isize - 2) as usize;
                let last = (high.floor() as isize).clamp(0, count as isize - 2) as usize;
                first..=last
            };
            let vertex = |x: usize, z: usize| {
                t.world.point([
                    (x as f32 - (width - 1) as f32 * 0.5) * spacing,
                    t.field.heights()[z * width + x],
                    (z as f32 - (depth - 1) as f32 * 0.5) * spacing,
                ])
            };
            for z in range(a[2], b[2], expansion[2], depth) {
                let row_min = (z as f32 - (depth - 1) as f32 * 0.5) * spacing - expansion[2];
                let row_max = row_min + spacing + 2. * expansion[2];
                let dz = b[2] - a[2];
                let (enter, exit) = if dz.abs() < 1e-8 {
                    if a[2] < row_min || a[2] > row_max {
                        continue;
                    }
                    (0., 1.)
                } else {
                    let u = (row_min - a[2]) / dz;
                    let v = (row_max - a[2]) / dz;
                    (u.min(v).max(0.), u.max(v).min(1.))
                };
                if enter > exit {
                    continue;
                }
                let x0 = a[0] + (b[0] - a[0]) * enter;
                let x1 = a[0] + (b[0] - a[0]) * exit;
                for x in range(x0, x1, expansion[0], width) {
                    let indices = [
                        z * width + x,
                        (z + 1) * width + x,
                        z * width + x + 1,
                        (z + 1) * width + x + 1,
                    ];
                    let low = a[1].min(b[1]) - expansion[1];
                    let high = a[1].max(b[1]) + expansion[1];
                    if indices.iter().all(|&i| t.field.heights()[i] < low)
                        || indices.iter().all(|&i| t.field.heights()[i] > high)
                    {
                        continue;
                    }
                    let [p, q, r, s] = [
                        vertex(x, z),
                        vertex(x, z + 1),
                        vertex(x + 1, z),
                        vertex(x + 1, z + 1),
                    ];
                    for triangle in [[p, q, r], [r, q, s]] {
                        visit(t.object, triangle);
                    }
                }
            }
        }
        Ok(())
    }

    /// Sweep a world-space sphere against heightfield triangle surfaces.
    /// Initial surface penetration returns distance zero.
    pub fn cast_sphere(
        &self,
        origin: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<SphereCastHit>, String> {
        self.cast_sphere_impl(origin, radius, direction, max, exclude, None)
    }

    /// Return the first sphere contact per terrain object in distance and ID order.
    pub fn cast_sphere_all(
        &self,
        origin: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<SphereCastHit>, String> {
        let mut hits = Vec::new();
        self.cast_sphere_impl(origin, radius, direction, max, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_sphere_impl(
        &self,
        origin: [f32; 3],
        radius: f32,
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<SphereCastHit>>,
    ) -> Result<Option<SphereCastHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !(0.001..=1000.).contains(&radius)
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid terrain sphere cast".into());
        }
        let direction = direction.map(|v| v / length);
        let end: [f32; 3] = std::array::from_fn(|i| origin[i] + direction[i] * max);
        if !end.iter().all(|v| v.is_finite()) {
            return Err("Terrain sphere cast bounds overflow".into());
        }
        let mut best: Option<SphereCastHit> = None;
        for terrain in &self.terrain {
            if exclude == Some(terrain.object)
                || (0..3).any(|i| {
                    origin[i].min(end[i]) - radius > terrain.bounds[1][i]
                        || origin[i].max(end[i]) + radius < terrain.bounds[0][i]
                })
            {
                continue;
            }
            let mut object_best: Option<SphereCastHit> = None;
            let a = terrain.inverse.point(origin);
            let b = terrain.inverse.point(end);
            let axes =
                [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|v| terrain.inverse.vector(v));
            let expansion: [f32; 3] = std::array::from_fn(|i| {
                radius * axes.iter().map(|v| v[i] * v[i]).sum::<f32>().sqrt()
            });
            if !a.iter().chain(&b).chain(&expansion).all(|v| v.is_finite()) {
                return Err("Terrain sphere cast transform overflow".into());
            }
            let low_y = a[1].min(b[1]) - expansion[1];
            let high_y = a[1].max(b[1]) + expansion[1];
            let (width, depth, spacing) = terrain.field.dimensions();
            let cell_range = |from: f32, to: f32, padding: f32, count: usize| {
                let offset = (count - 1) as f32 * 0.5;
                let low = (from.min(to) - padding) / spacing + offset;
                let high = (from.max(to) + padding) / spacing + offset;
                // Include the neighboring cell when the bound lies on a grid line.
                let first = (low.floor() as isize)
                    .saturating_sub(1)
                    .clamp(0, count as isize - 2) as usize;
                let last = (high.floor() as isize).clamp(0, count as isize - 2) as usize;
                first..=last
            };
            let vertex = |x: usize, z: usize| {
                terrain.world.point([
                    (x as f32 - (width - 1) as f32 * 0.5) * spacing,
                    terrain.field.heights()[z * width + x],
                    (z as f32 - (depth - 1) as f32 * 0.5) * spacing,
                ])
            };
            for z in cell_range(a[2], b[2], expansion[2], depth) {
                // Clip the swept center segment to this expanded row before
                // choosing columns. Long diagonal casts then visit a strip.
                let row_min = (z as f32 - (depth - 1) as f32 * 0.5) * spacing - expansion[2];
                let row_max = row_min + spacing + 2. * expansion[2];
                let dz = b[2] - a[2];
                let (enter, exit) = if dz.abs() < 1e-8 {
                    if a[2] < row_min || a[2] > row_max {
                        continue;
                    }
                    (0., 1.)
                } else {
                    let t0 = (row_min - a[2]) / dz;
                    let t1 = (row_max - a[2]) / dz;
                    (t0.min(t1).max(0.), t0.max(t1).min(1.))
                };
                if enter > exit {
                    continue;
                }
                let x0 = a[0] + (b[0] - a[0]) * enter;
                let x1 = a[0] + (b[0] - a[0]) * exit;
                for x in cell_range(x0, x1, expansion[0], width) {
                    let heights = terrain.field.heights();
                    let indices = [
                        z * width + x,
                        (z + 1) * width + x,
                        z * width + x + 1,
                        (z + 1) * width + x + 1,
                    ];
                    if indices.iter().all(|&i| heights[i] < low_y)
                        || indices.iter().all(|&i| heights[i] > high_y)
                    {
                        continue;
                    }
                    let [p, q, r, s] = [
                        vertex(x, z),
                        vertex(x, z + 1),
                        vertex(x + 1, z),
                        vertex(x + 1, z + 1),
                    ];
                    for triangle in [[p, q, r], [r, q, s]] {
                        let position = closest_triangle(origin, triangle);
                        let delta: [f32; 3] = std::array::from_fn(|i| origin[i] - position[i]);
                        let overlap = delta.iter().map(|v| v * v).sum::<f32>() < radius * radius;
                        let hit = if overlap {
                            Some((0., position, unit(delta).unwrap_or(direction.map(|v| -v))))
                        } else {
                            sweep_triangle(
                                origin,
                                direction,
                                radius,
                                triangle,
                                object_best.or(best).map_or(max, |h| h.distance),
                            )
                        };
                        if let Some((distance, position, normal)) = hit {
                            if object_best.is_none_or(|h| distance < h.distance)
                                && best.is_none_or(|h| {
                                    (distance, terrain.object) < (h.distance, h.object)
                                })
                            {
                                object_best = Some(SphereCastHit {
                                    object: terrain.object,
                                    distance,
                                    position,
                                    normal,
                                    center: std::array::from_fn(|i| {
                                        origin[i] + direction[i] * distance
                                    }),
                                });
                            }
                        }
                    }
                }
            }
            if let Some(hit) = object_best {
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    pub fn new(scene: &Scene) -> Result<Self, String> {
        let mut terrain = Vec::new();
        for (object, world) in scene.objects.iter().zip(scene.world_transforms()?) {
            let Some(id) = object.mesh else { continue };
            let Some(field) = scene.terrain(id) else {
                continue;
            };
            let (Some(inverse), Some(normal)) = (world.inverse(), world.normal_transform()) else {
                continue;
            };
            let bounds = scene.asset(id).ok_or("Missing terrain mesh")?.mesh.bounds();
            let mut transformed = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for corner in 0..8 {
                let p = world.point(std::array::from_fn(|i| bounds[(corner >> i) & 1][i]));
                for i in 0..3 {
                    transformed[0][i] = transformed[0][i].min(p[i]);
                    transformed[1][i] = transformed[1][i].max(p[i]);
                }
            }
            terrain.push(Terrain {
                object: object.id,
                field: field.clone(),
                world,
                inverse,
                normal,
                bounds: transformed,
            });
        }
        Ok(Self { terrain })
    }

    pub fn ground(&self, x: f32, z: f32) -> Option<(f32, [f32; 3])> {
        let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
        for t in &self.terrain {
            if x >= t.bounds[0][0]
                && x <= t.bounds[1][0]
                && z >= t.bounds[0][2]
                && z <= t.bounds[1][2]
            {
                top = top.max(t.bounds[1][1]);
                bottom = bottom.min(t.bounds[0][1]);
            }
        }
        if !top.is_finite() || !bottom.is_finite() {
            return None;
        }
        self.surface(x, z, top + 1., bottom - 1.)
    }

    /// Query terrain triangles in world space. The direction is normalized internally.
    pub fn raycast(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Option<crate::ColliderHit>, String> {
        self.raycast_impl(origin, direction, max, exclude, None)
    }

    /// Return the first surface hit per terrain object in distance and ID order.
    pub fn raycast_all(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<crate::ColliderHit>, String> {
        let mut hits = Vec::new();
        self.raycast_impl(origin, direction, max, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn raycast_impl(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<crate::ColliderHit>>,
    ) -> Result<Option<crate::ColliderHit>, String> {
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max.is_finite()
            || max < 0.
        {
            return Err("Invalid terrain ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<crate::ColliderHit> = None;
        for terrain in &self.terrain {
            if exclude == Some(terrain.object) {
                continue;
            }
            let Some(local) = terrain.field.raycast(
                terrain.inverse.point(origin),
                terrain.inverse.vector(direction),
            ) else {
                continue;
            };
            let position = terrain.world.point(local);
            let distance = (0..3)
                .map(|i| (position[i] - origin[i]) * direction[i])
                .sum::<f32>();
            if distance < 0.
                || distance > max
                || best.is_some_and(|h| (distance, terrain.object) >= (h.distance, h.object))
            {
                continue;
            }
            let Some((_, n)) = terrain.field.surface_at(local[0], local[2]) else {
                continue;
            };
            let n = terrain.normal.vector(n);
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < 1e-8 {
                continue;
            }
            let normal = n.map(|v| v / length);
            let hit = crate::ColliderHit {
                object: terrain.object,
                position,
                normal,
                distance,
            };
            if let Some(hits) = hits.as_deref_mut() {
                hits.push(hit);
            } else {
                best = Some(hit);
            }
        }
        Ok(best)
    }

    /// Distance to the first terrain triangle along a world-space ray.
    pub(crate) fn ray_distance(
        &self,
        origin: [f32; 3],
        direction: [f32; 3],
        max: f32,
    ) -> Option<f32> {
        let mut best = max;
        let mut found = false;
        for t in &self.terrain {
            let Some(local) = t
                .field
                .raycast(t.inverse.point(origin), t.inverse.vector(direction))
            else {
                continue;
            };
            let p = t.world.point(local);
            let distance: f32 = (0..3).map(|i| (p[i] - origin[i]) * direction[i]).sum();
            if distance >= 0. && distance <= best {
                best = distance;
                found = true;
            }
        }
        found.then_some(best)
    }

    /// Conservative world-space height range of the cached terrain surfaces.
    pub fn height_bounds(&self) -> Option<[f32; 2]> {
        let first = self.terrain.first()?;
        let mut bounds = [first.bounds[0][1], first.bounds[1][1]];
        for terrain in &self.terrain[1..] {
            bounds[0] = bounds[0].min(terrain.bounds[0][1]);
            bounds[1] = bounds[1].max(terrain.bounds[1][1]);
        }
        Some(bounds)
    }

    /// Highest upward-facing surface between the supplied world heights.
    pub fn surface(&self, x: f32, z: f32, ceiling: f32, floor: f32) -> Option<(f32, [f32; 3])> {
        if ![x, z, ceiling, floor].iter().all(|v| v.is_finite()) || ceiling < floor {
            return None;
        }
        let mut best: Option<(f32, [f32; 3])> = None;
        for t in &self.terrain {
            if x < t.bounds[0][0]
                || x > t.bounds[1][0]
                || z < t.bounds[0][2]
                || z > t.bounds[1][2]
                || ceiling < t.bounds[0][1]
                || floor > t.bounds[1][1]
            {
                continue;
            }
            let origin = t.inverse.point([x, ceiling, z]);
            let direction = t.inverse.vector([0., -1., 0.]);
            let local = if direction[0].abs() < 1e-7 && direction[2].abs() < 1e-7 {
                t.field
                    .surface_at(origin[0], origin[2])
                    .map(|(y, _)| [origin[0], y, origin[2]])
            } else {
                t.field.raycast(origin, direction)
            };
            let Some(local) = local else { continue };
            let y = t.world.point(local)[1];
            if y > ceiling + 1e-4 || y < floor || best.is_some_and(|(h, _)| y <= h) {
                continue;
            }
            let Some((_, n)) = t.field.surface_at(local[0], local[2]) else {
                continue;
            };
            let n = t.normal.vector(n);
            let len = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            if len.is_finite() && len > 1e-8 && n[1] / len > 0.0001 {
                best = Some((y, n.map(|v| v / len)));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "synthetic CPU benchmark"]
    fn benchmark_rigid_terrain_contacts() {
        use std::{hint::black_box, time::Instant};
        let scene = collision_scene(
            HeightField::flat(129, 129, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rotation = gana_core::Rotation::from_scaled_axis([0., 0.2, 0.1]).unwrap();
        let bodies: Vec<_> = (0..256)
            .map(|i| {
                crate::RigidBox::new(
                    [(i % 16) as f32 * 6. - 45., 0.4, (i / 16) as f32 * 6. - 45.],
                    [0.5; 3],
                    1.,
                    rotation,
                )
                .unwrap()
            })
            .collect();
        let mut times = Vec::new();
        for _ in 0..15 {
            let start = Instant::now();
            for body in &bodies {
                black_box(terrain.rigid_box_contacts(black_box(body), None).unwrap());
            }
            times.push(start.elapsed());
        }
        times.sort_unstable();
        eprintln!("256 oriented terrain contact queries median {:?}", times[7]);
    }

    #[test]
    fn terrain_contacts_refresh_after_box_pair_position_correction() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let body =
            |y| crate::RigidBox::new([0.1, y, 0.2], [0.5; 3], 1., Default::default()).unwrap();
        world
            .insert(2, body(0.5), false, Default::default())
            .unwrap();
        world
            .insert(3, body(1.1), true, Default::default())
            .unwrap();
        let stats = world
            .step_with_terrain(0.001, &terrain, Default::default())
            .unwrap();
        assert_eq!(stats.terrain_contact_queries, 2);
        assert_eq!(stats.terrain_contact_refreshes, 1);
        let y = world.body(2).unwrap().position()[1];
        assert!((0.39..0.42).contains(&y), "{y}");
    }

    #[test]
    fn terrain_sweeps_prevent_fast_translating_boxes_from_tunneling() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        let mut body =
            crate::RigidBox::new([0.1, 3., 0.2], [0.5; 3], 1., Default::default()).unwrap();
        body.set_velocity([0., -1000., 0.]).unwrap();
        world.insert(2, body, false, Default::default()).unwrap();
        let mut discrete = world.clone();
        discrete
            .step_with_terrain(0.005, &terrain, Default::default())
            .unwrap();
        assert!(discrete.body(2).unwrap().position()[1] < -1.);
        let stats = world
            .step_with_terrain_sweeps(0.005, &terrain, Default::default())
            .unwrap();
        assert!(stats.terrain_sweeps > 0 && stats.terrain_sweep_hits > 0);
        assert!(world.body(2).unwrap().position()[1] > 0.45);
        assert!(world.body(2).unwrap().velocity()[1] > -1.);
    }

    #[test]
    fn rotating_terrain_sweep_reports_discrete_fallback() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut body =
            crate::RigidBox::new([0.1, 3., 0.2], [0.5; 3], 1., Default::default()).unwrap();
        body.set_velocity([0., -1., 0.]).unwrap();
        body.set_angular_velocity([0., 1., 0.]).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        world.insert(2, body, false, Default::default()).unwrap();
        let stats = world
            .step_with_terrain_sweeps(0.001, &terrain, Default::default())
            .unwrap();
        assert_eq!(stats.terrain_sweep_rotation_fallbacks, 1);
        assert_eq!(stats.terrain_sweeps, 0);
        assert_eq!(stats.terrain_contact_queries, 1);
        assert_eq!(stats.terrain_contact_refreshes, 0);
        assert_eq!(stats.terrain_sweep_budget_exhaustions, 0);
    }

    #[test]
    fn rigid_terrain_sweep_handles_rotation_and_initial_motion() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rotation =
            gana_core::Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_4]).unwrap();
        let body = crate::RigidBox::new([0.1, 3., 0.2], [0.5; 3], 1., rotation).unwrap();
        let hit = terrain
            .sweep_rigid_box(&body, [0., -2., 0.], 5., None)
            .unwrap()
            .unwrap();
        assert!((hit.distance - (3. - 0.5 * 2_f32.sqrt())).abs() < 0.001);
        assert!(hit.normal[1] > 0.99 && hit.point[1].abs() < 0.001);
        assert!(terrain
            .sweep_rigid_box(&body, [0., -1., 0.], 1., None)
            .unwrap()
            .is_none());
        assert!(terrain
            .sweep_rigid_box(&body, [0., -1., 0.], 5., Some(1))
            .unwrap()
            .is_none());
        assert!(terrain.sweep_rigid_box(&body, [0.; 3], 5., None).is_err());
        let overlapping =
            crate::RigidBox::new([0.1, 0.49, 0.2], [0.5; 3], 1., Default::default()).unwrap();
        assert!(terrain
            .sweep_rigid_box(&overlapping, [0., -1., 0.], 1., None)
            .unwrap()
            .is_some());
        assert!(terrain
            .sweep_rigid_box(&overlapping, [0., 1., 0.], 1., None)
            .unwrap()
            .is_none());
    }

    #[test]
    fn rigid_contacts_follow_transformed_terrain_normals() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform {
                rotation: [0., 0., 30.],
                scale: [1.5, 1., 1.],
                ..Default::default()
            },
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rotation =
            gana_core::Rotation::from_scaled_axis([0., 0., 30_f32.to_radians()]).unwrap();
        let normal = rotation.rotate_vector([0., 1., 0.]);
        let body = crate::RigidBox::new(normal.map(|v| v * 0.45), [0.5; 3], 1., rotation).unwrap();
        let contacts = terrain.rigid_box_contacts(&body, None).unwrap();
        assert_eq!(contacts.len(), 1);
        assert!((contacts[0].penetration - 0.05).abs() < 0.001);
        assert!(
            (0..3)
                .map(|i| contacts[0].normal[i] * normal[i])
                .sum::<f32>()
                > 0.999
        );
    }

    #[test]
    fn scene_rigid_terrain_fixed_clock_preserves_history_on_failure() {
        let mut scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        scene.objects.push(gana_core::SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "body".into(),
            transform: Transform {
                position: [0.1, 0.51, 0.2],
                ..Default::default()
            },
        });
        scene.box_colliders.push(gana_core::BoxCollider {
            object: 2,
            half_extents: [0.5; 3],
            trigger: false,
            body: Some(Default::default()),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut preview = crate::SceneRigidBoxes::from_scene_boxes(&scene).unwrap();
        let mut manual = preview.clone();
        let mut framed = preview.clone();
        let mut expected = crate::RigidStepStats::default();
        for _ in 0..2 {
            expected.accumulate(
                manual
                    .step_with_terrain_sweeps(1. / 60., &terrain, Default::default())
                    .unwrap(),
            );
        }
        let mut frame_clock = crate::FixedClock::new(60., 4).unwrap();
        let (plan, stats) = framed
            .advance_frame_with_terrain_sweeps_and_stats(
                &mut frame_clock,
                2. / 60.,
                &terrain,
                Default::default(),
            )
            .unwrap();
        assert_eq!(plan.steps, 2);
        assert_eq!(stats, expected);
        assert_eq!(
            framed.world().state_fingerprint(),
            manual.world().state_fingerprint()
        );
        let (plan, stats) = framed
            .advance_frame_with_terrain_sweeps_and_stats(
                &mut frame_clock,
                0.,
                &terrain,
                Default::default(),
            )
            .unwrap();
        assert_eq!(plan.steps, 0);
        assert_eq!(stats, crate::RigidStepStats::default());
        let mut clock = crate::FixedClock::new(60., 4).unwrap();
        let fingerprint = preview.world().state_fingerprint();
        let before = preview.interpolated_pose(2, 0.5).unwrap();
        assert!(preview
            .advance_frame_with_terrain(
                &mut clock,
                0.,
                &terrain,
                crate::RigidBoxMaterial {
                    restitution: f32::NAN,
                    ..Default::default()
                }
            )
            .is_err());
        assert_eq!(preview.world().state_fingerprint(), fingerprint);
        assert_eq!(preview.interpolated_pose(2, 0.5).unwrap(), before);
        let mut fast = preview.clone();
        fast.set_velocity(2, [0., -1000., 0.]).unwrap();
        let mut fast_clock = crate::FixedClock::new(60., 4).unwrap();
        fast.advance_frame_with_terrain_sweeps(
            &mut fast_clock,
            1. / 60.,
            &terrain,
            Default::default(),
        )
        .unwrap();
        assert!(fast.world().body(2).unwrap().position()[1] > 0.45);
        for _ in 0..60 {
            preview
                .advance_frame_with_terrain(&mut clock, 1. / 60., &terrain, Default::default())
                .unwrap();
        }
        assert!((preview.world().body(2).unwrap().position()[1] - 0.5).abs() < 0.03);
        assert!(preview.interpolated_pose(2, 0.5).unwrap().is_some());
    }

    #[test]
    fn rigid_terrain_contacts_respect_rotation_and_exclusion() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let rotation =
            gana_core::Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_4]).unwrap();
        let body = crate::RigidBox::new([0.1, 0.6, 0.2], [0.5; 3], 1., rotation).unwrap();
        let contacts = terrain.rigid_box_contacts(&body, None).unwrap();
        assert_eq!(contacts.len(), 1);
        let contact = &contacts[0];
        assert_eq!(contact.object, 1);
        assert!(contact.normal[1] > 0.99);
        assert!((contact.penetration - (0.5 * 2_f32.sqrt() - 0.6)).abs() < 0.001);
        assert!(!contact.points.is_empty() && contact.points.len() <= 4);
        assert!(contact.points.iter().all(|p| p[1].abs() < 0.0001));
        assert!(terrain
            .rigid_box_contacts(&body, Some(1))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn rigid_world_lands_on_terrain_and_rejects_invalid_material_atomically() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut world = crate::RigidBoxWorld::default();
        world
            .insert(
                2,
                crate::RigidBox::new([0.1, 2., 0.2], [0.5; 3], 1., gana_core::Rotation::default())
                    .unwrap(),
                false,
                Default::default(),
            )
            .unwrap();
        let before = world.body(2).unwrap().clone();
        assert!(world
            .step_with_terrain(
                0.01,
                &terrain,
                crate::RigidBoxMaterial {
                    friction: f32::NAN,
                    ..Default::default()
                }
            )
            .is_err());
        assert_eq!(world.body(2).unwrap(), &before);
        let mut contacts = 0;
        for _ in 0..240 {
            contacts += world
                .step_with_terrain(1. / 120., &terrain, Default::default())
                .unwrap()
                .contact_point_solves;
        }
        let body = world.body(2).unwrap();
        assert!(contacts > 0);
        assert!(
            (body.position()[1] - 0.5).abs() < 0.03,
            "{:?}",
            body.position()
        );
        assert!(body.velocity()[1].abs() < 0.1, "{:?}", body.velocity());
    }

    #[test]
    fn rigid_terrain_respects_material_and_collision_masks() {
        let scene = collision_scene(
            HeightField::flat(9, 9, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let material = crate::RigidBoxMaterial {
            restitution: 1.,
            friction: 0.,
        };
        let mut world = crate::RigidBoxWorld::default();
        let mut body =
            crate::RigidBox::new([0.1, 0.51, 0.2], [0.5; 3], 1., Default::default()).unwrap();
        body.set_velocity([0., -3., 0.]).unwrap();
        world.insert(2, body, false, material).unwrap();
        let mut filtered = world.clone();
        filtered
            .set_collision_filter(
                2,
                crate::RigidCollisionFilter {
                    membership: 1,
                    mask: 0,
                },
            )
            .unwrap();
        let stats = world.step_with_terrain(0.01, &terrain, material).unwrap();
        let no_contacts = filtered
            .step_with_terrain(0.01, &terrain, material)
            .unwrap();
        assert!(stats.terrain_manifold_solves > 0 && stats.terrain_contact_point_solves > 0);
        assert_eq!(no_contacts.terrain_manifold_solves, 0);
        assert!(world.body(2).unwrap().velocity()[1] > 0.);
        assert!(filtered.body(2).unwrap().position()[1] < 0.5);
    }

    #[test]
    fn collision_caches_rebase_together_without_rebuilding_geometry() {
        let scene = collision_scene(
            HeightField::flat(5, 5, 1., 0.).unwrap(),
            Transform {
                position: [1., 2., 3.],
                scale: [2., 1., 1.],
                ..Default::default()
            },
        );
        let mut boxes = crate::CollisionWorld::default();
        boxes
            .sync(
                &scene,
                &[gana_core::BoxCollider {
                    object: 1,
                    half_extents: [0.5; 3],
                    trigger: true,
                    body: None,
                }],
            )
            .unwrap();
        let mut meshes = crate::MeshCollision::from_scene(&scene, &[1]).unwrap();
        let mut terrain = TerrainCollision::new(&scene).unwrap();
        let ray = [1.2, 6., 3.1];
        let direction = [0., -1., 0.];
        let before_box = boxes
            .raycast(ray, direction, 10., true, None)
            .unwrap()
            .unwrap();
        let before_mesh = meshes.raycast(ray, direction, 10., None).unwrap().unwrap();
        let before_terrain = terrain.raycast(ray, direction, 10., None).unwrap().unwrap();
        let mut invalid = gana_core::WorldOrigin::new(0.1, 1.).unwrap();
        assert!(crate::rebase_collision_caches(
            &mut invalid,
            [2.1, 0., 0.],
            &mut boxes,
            &mut meshes,
            &mut terrain
        )
        .is_err());
        assert_eq!(invalid.position(), [0.; 3]);
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let shift = crate::rebase_collision_caches(
            &mut origin,
            [5000., 0., 0.],
            &mut boxes,
            &mut meshes,
            &mut terrain,
        )
        .unwrap()
        .unwrap();
        let local = std::array::from_fn(|i| ray[i] - shift[i]);
        let after_box = boxes
            .raycast(local, direction, 10., true, None)
            .unwrap()
            .unwrap();
        let after_mesh = meshes
            .raycast(local, direction, 10., None)
            .unwrap()
            .unwrap();
        let after_terrain = terrain
            .raycast(local, direction, 10., None)
            .unwrap()
            .unwrap();
        for (a, b) in [
            (before_box, after_box),
            (before_mesh, after_mesh),
            (before_terrain, after_terrain),
        ] {
            assert_eq!(a.object, b.object);
            assert!((a.distance - b.distance).abs() < 0.001);
            for i in 0..3 {
                assert!((a.position[i] - (b.position[i] + shift[i])).abs() < 0.001);
            }
        }
    }
    use gana_core::{MeshAsset, SceneObject, TerrainAsset, Transform};

    fn collision_scene(field: HeightField, transform: Transform) -> Scene {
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
            transform,
        });
        scene
    }

    #[test]
    fn box_overlap_terrain_matches_mesh_and_respects_exclusion() {
        let scene = collision_scene(
            HeightField::flat(5, 5, 1., 0.).unwrap(),
            Transform {
                position: [1., 2., 3.],
                scale: [2., 1., 1.],
                ..Default::default()
            },
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mesh = crate::MeshCollision::from_scene(&scene, &[1]).unwrap();
        let center = [1.2, 2.25, 3.1];
        let a = terrain
            .overlap_box(center, [0.5; 3], None)
            .unwrap()
            .unwrap();
        let b = mesh.overlap_box(center, [0.5; 3], None).unwrap().unwrap();
        assert!((a.depth - 0.25).abs() < 0.001 && (a.depth - b.depth).abs() < 0.001);
        assert!(a.normal[1] > 0.999 && b.normal[1] > 0.999);
        assert!(terrain
            .overlap_box(center, [0.5; 3], Some(1))
            .unwrap()
            .is_none());
        assert!(mesh
            .overlap_box(center, [0.5; 3], Some(1))
            .unwrap()
            .is_none());
        assert!(terrain
            .overlap_box([1., 2.5, 3.], [0.5; 3], None)
            .unwrap()
            .is_none());
        assert!(terrain.overlap_box([f32::NAN; 3], [0.5; 3], None).is_err());
    }

    #[test]
    fn box_cast_terrain_faces_edges_and_initial_motion() {
        let scene = collision_scene(
            HeightField::flat(5, 5, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let cast = |p, d| terrain.cast_box(p, [0.5; 3], d, 10., None).unwrap();
        let hit = cast([0., 3., 0.], [0., -2., 0.]).unwrap();
        assert!((hit.distance - 2.5).abs() < 1e-5);
        assert!(hit.normal[1] > 0.999);
        assert!(cast([2.4, 3., 0.], [0., -1., 0.]).is_some());
        assert!(cast([2.6, 3., 0.], [0., -1., 0.]).is_none());
        assert_eq!(cast([0., 0.5, 0.], [0., -1., 0.]).unwrap().distance, 0.);
        assert!(cast([0., 0.5, 0.], [0., 1., 0.]).is_none());
        assert!(cast([-2., 0.5, 0.], [1., 0., 0.]).is_none());
        assert!(cast([-3., 0.5, 0.], [1., 0., 0.]).is_none());
        assert!(terrain
            .cast_box([0., 3., 0.], [0.5; 3], [0., -1., 0.], 10., Some(1))
            .unwrap()
            .is_none());
        assert!(terrain
            .cast_box([0.; 3], [0.; 3], [0., -1., 0.], 1., None)
            .is_err());
        assert!(terrain
            .cast_box([0.; 3], [0.5; 3], [f32::NAN; 3], 1., None)
            .is_err());
    }

    #[test]
    fn box_cast_terrain_matches_transformed_mesh_sweeps() {
        let heights = (0..17 * 17)
            .map(|i| ((i % 17) as f32 * 0.4).sin() * ((i / 17) as f32 * 0.3).cos())
            .collect();
        let scene = collision_scene(
            HeightField::new(17, 17, 0.75, heights).unwrap(),
            Transform {
                rotation: [12., 25., 0.],
                scale: [1.5, 0.8, 1.],
                ..Default::default()
            },
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mesh = crate::MeshCollision::from_scene(&scene, &[1]).unwrap();
        for i in 0..300 {
            let origin = [
                ((i * 37 % 101) as f32 - 50.) * 0.25,
                5.,
                ((i * 61 % 103) as f32 - 51.) * 0.25,
            ];
            let direction = [
                ((i * 13 % 21) as f32 - 10.) * 0.1,
                -1.,
                ((i * 7 % 19) as f32 - 9.) * 0.1,
            ];
            let half = [0.2, 0.35, 0.3];
            let a = terrain
                .cast_box(origin, half, direction, 20., None)
                .unwrap();
            let b = mesh.cast_box(origin, half, direction, 20., None).unwrap();
            assert_eq!(a.is_some(), b.is_some(), "query {i}");
            if let (Some(a), Some(b)) = (a, b) {
                assert!((a.distance - b.distance).abs() < 0.001, "query {i}");
            }
        }
    }

    #[test]
    fn sphere_cast_terrain_faces_edges_and_transforms() {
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
            transform: Transform {
                position: [0., 2., 0.],
                scale: [2., 1., 1.],
                ..Default::default()
            },
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let cast = |p| {
            terrain
                .cast_sphere(p, 0.5, [0., -2., 0.], 10., None)
                .unwrap()
        };
        let face = cast([0., 5., 0.]).unwrap();
        assert!((face.distance - 2.5).abs() < 1e-4);
        assert!(face.normal[1] > 0.999);
        let edge = cast([4.3, 5., 0.]).unwrap();
        assert!((edge.distance - 2.6).abs() < 1e-4);
        assert!(cast([4.6, 5., 0.]).is_none());
        assert_eq!(cast([0., 2.2, 0.]).unwrap().distance, 0.);
        assert!(terrain
            .cast_sphere([0., 5., 0.], 0.5, [0., -1., 0.], 10., Some(1))
            .unwrap()
            .is_none());
        assert!(terrain
            .cast_sphere([0.; 3], 0., [0., -1., 0.], 1., None)
            .is_err());
        let play = crate::PlaySession::new(&scene, [0., 2., 0.]).unwrap();
        let hit = play
            .spherecast_scene([0., 5., 0.], 0.5, [0., -1., 0.], 10., false, None)
            .unwrap()
            .unwrap();
        assert!((hit.distance - 2.5).abs() < 1e-4);
        let rig = crate::CameraRig {
            mode: crate::CameraMode::ThirdPerson,
            ..Default::default()
        };
        let pose = play.camera_pose(&rig, 0., 0.8).unwrap();
        let expected_z = -(rig.eye_height - rig.collision_padding) / 0.8_f32.tan();
        assert!((pose.position[2] - expected_z).abs() < 0.001);
    }

    #[test]
    fn row_clipping_matches_mesh_sweeps_on_uneven_terrain() {
        let heights = (0..17 * 17)
            .map(|i| ((i % 17) as f32 * 0.4).sin() * ((i / 17) as f32 * 0.3).cos())
            .collect();
        let field = HeightField::new(17, 17, 0.75, heights).unwrap();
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
            transform: Transform {
                rotation: [12., 25., 0.],
                scale: [1.5, 0.8, 1.],
                ..Default::default()
            },
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mesh = crate::MeshCollision::from_scene(&scene, &[1]).unwrap();
        for i in 0..300 {
            let x = ((i * 37 % 101) as f32 - 50.) * 0.4;
            let z = ((i * 61 % 103) as f32 - 51.) * 0.4;
            let origin = [x, 5., z];
            let direction = [
                ((i * 13 % 21) as f32 - 10.) * 0.1,
                -1.,
                ((i * 7 % 19) as f32 - 9.) * 0.1,
            ];
            let a = terrain
                .cast_sphere(origin, 0.3, direction, 20., None)
                .unwrap();
            let b = mesh.cast_sphere(origin, 0.3, direction, 20., None).unwrap();
            assert_eq!(a.is_some(), b.is_some(), "query {i}");
            if let (Some(a), Some(b)) = (a, b) {
                assert!(
                    (a.distance - b.distance).abs() < 0.001,
                    "query {i}: {} vs {}",
                    a.distance,
                    b.distance
                );
            }
        }
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn terrain_box_cast_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        let scene = collision_scene(
            HeightField::flat(257, 257, 1., 0.).unwrap(),
            Transform::default(),
        );
        let terrain = TerrainCollision::new(&scene).unwrap();
        for (label, origin, direction, distance, iterations) in [
            ("vertical", [0., 5., 0.], [0., -1., 0.], 10., 1000),
            ("diagonal", [-100., 1., -100.], [1., -0.01, 1.], 300., 20),
        ] {
            let start = Instant::now();
            for _ in 0..iterations {
                black_box(
                    terrain
                        .cast_box(black_box(origin), [0.25; 3], direction, distance, None)
                        .unwrap(),
                );
            }
            eprintln!(
                "{label}: {:.3} ms/query ({iterations} queries)",
                start.elapsed().as_secs_f64() * 1000. / iterations as f64
            );
        }
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn terrain_sphere_cast_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        let field = HeightField::flat(257, 257, 1., 0.).unwrap();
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
            transform: Transform::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        for (label, origin, direction, distance, iterations) in [
            ("vertical", [0., 5., 0.], [0., -1., 0.], 10., 1000),
            ("diagonal", [-100., 1., -100.], [1., -0.01, 1.], 300., 20),
        ] {
            let start = Instant::now();
            for _ in 0..iterations {
                black_box(
                    terrain
                        .cast_sphere(black_box(origin), 0.25, direction, distance, None)
                        .unwrap(),
                );
            }
            eprintln!(
                "{label}: {:.3} ms/query ({iterations} queries)",
                start.elapsed().as_secs_f64() * 1000. / iterations as f64
            );
        }
    }

    #[test]
    fn cached_surface_matches_world_raycast_on_transformed_terrain() {
        let field = HeightField::flat(17, 17, 1., 2.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Terrain".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Terrain".into(),
            transform: Transform {
                position: [4., 3., -2.],
                rotation: [15., 25., 0.],
                scale: [2., 1., 1.5],
            },
        });
        let cache = TerrainCollision::new(&scene).unwrap();
        let p = scene.world_transforms().unwrap()[0].point([0., 2., 0.]);
        let (height, normal) = cache.ground(p[0], p[2]).unwrap();
        let hit = scene
            .terrain_raycast([p[0], 100., p[2]], [0., -1., 0.], 200., None)
            .unwrap()
            .unwrap();
        assert!((height - hit.position[1]).abs() < 0.001);
        assert!((normal[1] - hit.normal[1]).abs() < 0.001);
        assert!(cache.ground(1000., 1000.).is_none());
        let cached = cache
            .raycast([p[0], 100., p[2]], [0., -2., 0.], 200., None)
            .unwrap()
            .unwrap();
        assert_eq!(cached.object, hit.object);
        assert!((cached.distance - hit.distance).abs() < 0.001);
        assert!((cached.normal[1] - hit.normal[1]).abs() < 0.001);
        assert!(cache
            .raycast([p[0], 100., p[2]], [0., -1., 0.], 200., Some(1))
            .unwrap()
            .is_none());
        assert!(cache
            .raycast([p[0], 100., p[2]], [0.; 3], 200., None)
            .is_err());
        let play = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        let unified = play
            .raycast_scene([p[0], 100., p[2]], [0., -1., 0.], 200., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(unified.object, 1);
        assert!((unified.distance - hit.distance).abs() < 0.001);
    }
}
