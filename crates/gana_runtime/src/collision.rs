pub use gana_core::BoxCollider;
use gana_core::{Affine, Scene};
use std::collections::{HashMap, HashSet};

type V = [f32; 3];
struct QueryFilter {
    include_triggers: bool,
    exclude: Option<u64>,
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: V, b: V) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColliderHit {
    pub object: u64,
    pub position: V,
    pub normal: V,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCastHit {
    pub object: u64,
    /// World-space center of the moving box at impact.
    pub center: V,
    pub normal: V,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SphereCastHit {
    pub object: u64,
    /// World-space sphere center at first contact.
    pub center: V,
    pub position: V,
    pub normal: V,
    pub distance: f32,
}

fn add_scaled(a: V, b: V, t: f32) -> V {
    std::array::from_fn(|i| a[i] + b[i] * t)
}

/// Minimum translation to separate a box from a two-sided surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxOverlap {
    pub object: u64,
    pub normal: V,
    pub depth: f32,
}

/// Penetration of a sphere against one collision object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SphereOverlap {
    pub object: u64,
    pub position: V,
    /// Direction to move the sphere out of the surface.
    pub normal: V,
    pub depth: f32,
}

pub(crate) fn sphere_triangle_overlap(
    center: V,
    radius: f32,
    triangle: [V; 3],
) -> Option<(f32, V, V)> {
    let position = closest_triangle(center, triangle);
    let delta = sub(center, position);
    let distance = dot(delta, delta).sqrt();
    if !distance.is_finite() || distance >= radius {
        return None;
    }
    let normal = unit(delta).or_else(|| {
        unit(cross(
            sub(triangle[1], triangle[0]),
            sub(triangle[2], triangle[0]),
        ))
    })?;
    Some((radius - distance, position, normal))
}

pub(crate) fn box_triangle_overlap(center: V, half: V, triangle: [V; 3]) -> Option<(f32, V)> {
    let basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let edges = std::array::from_fn::<_, 3, _>(|i| sub(triangle[(i + 1) % 3], triangle[i]));
    let face = cross(edges[0], edges[1]);
    if dot(face, face) < 1e-20 {
        return None;
    }
    let axes = [face]
        .into_iter()
        .chain(basis)
        .chain(basis.into_iter().flat_map(|a| edges.map(|b| cross(a, b))));
    let (mut depth, mut normal) = (f32::INFINITY, [0.; 3]);
    for axis in axes {
        let length = dot(axis, axis).sqrt();
        if length < 1e-8 {
            continue;
        }
        let axis = axis.map(|v| v / length);
        let radius: f32 = (0..3).map(|i| half[i] * axis[i].abs()).sum();
        let projections = triangle.map(|p| dot(p, axis));
        let low = projections.into_iter().fold(f32::INFINITY, f32::min) - radius;
        let high = projections.into_iter().fold(f32::NEG_INFINITY, f32::max) + radius;
        let offset = dot(center, axis);
        let (negative, positive) = (offset - low, high - offset);
        let d = negative.min(positive);
        if d <= 0. {
            return None;
        }
        if d < depth {
            depth = d;
            normal = if negative < positive {
                axis.map(|v| -v)
            } else {
                axis
            };
        }
    }
    depth.is_finite().then_some((depth, normal))
}

/// Sweep a world-axis-aligned box against a triangle using separating axes.
/// Contacts at the start are reported only when motion points into the surface.
pub(crate) fn sweep_box_triangle(
    center: V,
    half: V,
    direction: V,
    triangle: [V; 3],
    max: f32,
) -> Option<(f32, V)> {
    let basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    let edges = std::array::from_fn::<_, 3, _>(|i| sub(triangle[(i + 1) % 3], triangle[i]));
    let face = cross(edges[0], edges[1]);
    if dot(face, face) < 1e-20 {
        return None;
    }
    // A box moving along a touching plane cannot enter this triangle.
    // Reject grazing edge hits so sliding across triangle seams stays smooth.
    let face_normal = unit(face)?;
    let plane_speed = dot(direction, face_normal);
    let plane_offset = dot(sub(center, triangle[0]), face_normal).abs();
    let plane_radius: f32 = (0..3).map(|i| half[i] * face_normal[i].abs()).sum();
    if plane_speed.abs() < 1e-7 && plane_offset >= plane_radius - 1e-6 {
        return None;
    }
    let axes = basis
        .into_iter()
        .chain([face])
        .chain(basis.into_iter().flat_map(|a| edges.map(|b| cross(a, b))));
    let (mut enter, mut exit) = (0f32, max);
    let mut normal = direction.map(|v| -v);
    let mut overlap_normal = normal;
    let mut shallowest = f32::INFINITY;
    for axis in axes {
        let length = dot(axis, axis).sqrt();
        if length < 1e-8 {
            continue;
        }
        let axis = axis.map(|v| v / length);
        let radius: f32 = (0..3).map(|i| half[i] * axis[i].abs()).sum();
        let projections = triangle.map(|p| dot(p, axis));
        let low = projections.into_iter().fold(f32::INFINITY, f32::min) - radius;
        let high = projections.into_iter().fold(f32::NEG_INFINITY, f32::max) + radius;
        let offset = dot(center, axis);
        let speed = dot(direction, axis);
        let to_low = offset - low;
        let to_high = high - offset;
        let depth = to_low.min(to_high);
        if depth < shallowest {
            shallowest = depth;
            overlap_normal = if to_low < to_high {
                axis.map(|v| -v)
            } else {
                axis
            };
        }
        if speed.abs() < 1e-8 {
            if offset < low || offset > high {
                return None;
            }
            continue;
        }
        let a = (low - offset) / speed;
        let b = (high - offset) / speed;
        let near = a.min(b);
        if near > enter {
            enter = near;
            normal = if speed > 0. { axis.map(|v| -v) } else { axis };
        }
        exit = exit.min(a.max(b));
        if enter > exit {
            return None;
        }
    }
    if enter == 0. {
        if dot(direction, overlap_normal) >= -1e-6 {
            return None;
        }
        normal = overlap_normal;
    }
    Some((enter, normal))
}

pub(crate) fn unit(v: V) -> Option<V> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 1e-10).then(|| v.map(|x| x / length))
}

fn on_triangle(p: V, triangle: [V; 3], normal: V) -> bool {
    (0..3).all(|i| {
        let a = triangle[i];
        let edge = sub(triangle[(i + 1) % 3], a);
        dot(cross(edge, sub(p, a)), normal) >= -1e-5 * dot(edge, edge).sqrt()
    })
}

fn closest_segment(p: V, a: V, b: V) -> V {
    let edge = sub(b, a);
    let length = dot(edge, edge);
    let t = if length > 0. {
        dot(sub(p, a), edge) / length
    } else {
        0.
    };
    add_scaled(a, edge, t.clamp(0., 1.))
}

pub(crate) fn closest_triangle(p: V, triangle: [V; 3]) -> V {
    let [a, b, c] = triangle;
    if let Some(n) = unit(cross(sub(b, a), sub(c, a))) {
        let projected = add_scaled(p, n, -dot(sub(p, a), n));
        if on_triangle(projected, triangle, n) {
            return projected;
        }
    }
    (0..3)
        .map(|i| closest_segment(p, triangle[i], triangle[(i + 1) % 3]))
        .min_by(|&a, &b| {
            let d = |v| dot(sub(p, v), sub(p, v));
            d(a).total_cmp(&d(b))
        })
        .unwrap()
}

// Earliest approaching root for a moving point against a sphere or cylinder.
fn sweep_root(offset: V, velocity: V, radius: f32, limit: f32) -> Option<f32> {
    let a = dot(velocity, velocity);
    let b = dot(offset, velocity);
    let c = dot(offset, offset) - radius * radius;
    let discriminant = b * b - a * c;
    if a < 1e-12 || b >= 0. || discriminant < 0. {
        return None;
    }
    let denominator = -b + discriminant.sqrt();
    let t = if denominator > 0. {
        c / denominator
    } else {
        0.
    };
    (t >= 0. && t <= limit).then_some(t)
}

pub(crate) fn sweep_triangle(
    origin: V,
    direction: V,
    radius: f32,
    triangle: [V; 3],
    limit: f32,
) -> Option<(f32, V, V)> {
    let [a, b, c] = triangle;
    let face = unit(cross(sub(b, a), sub(c, a)))?;
    let mut best: Option<(f32, V, V)> = None;
    let mut accept = |t: f32, position: V| {
        let center = add_scaled(origin, direction, t);
        if let Some(normal) = unit(sub(center, position)) {
            if dot(direction, normal) < -1e-6 && best.is_none_or(|h| t < h.0) {
                best = Some((t, position, normal));
            }
        }
    };
    let speed = dot(direction, face);
    if speed.abs() > 1e-8 {
        for side in [-1., 1.] {
            let t = (side * radius - dot(sub(origin, a), face)) / speed;
            if t >= 0. && t <= limit && speed * side < 0. {
                let p = add_scaled(add_scaled(origin, direction, t), face, -side * radius);
                if on_triangle(p, triangle, face) {
                    accept(t, p);
                }
            }
        }
    }
    for i in 0..3 {
        let a = triangle[i];
        let b = triangle[(i + 1) % 3];
        let edge = sub(b, a);
        let length = dot(edge, edge);
        if length > 1e-12 {
            let offset = sub(origin, a);
            let perpendicular = |v| add_scaled(v, edge, -dot(v, edge) / length);
            if let Some(t) = sweep_root(
                perpendicular(offset),
                perpendicular(direction),
                radius,
                limit,
            ) {
                let along = dot(add_scaled(offset, direction, t), edge) / length;
                if (0. ..=1.).contains(&along) {
                    accept(t, add_scaled(a, edge, along));
                }
            }
        }
        if let Some(t) = sweep_root(sub(origin, a), direction, radius, limit) {
            accept(t, a);
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerEvent {
    pub trigger: u64,
    pub other: u64,
    pub entered: bool,
}

/// The interval during which a swept box intersects a trigger, in fractions of its displacement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriggerSweepHit {
    pub trigger: u64,
    pub enter: f32,
    pub exit: f32,
}

#[derive(Clone)]
struct Shape {
    spec: BoxCollider,
    world: Affine,
    inverse: Affine,
    normal: Affine,
    edges: [V; 3],
    bounds: [V; 2],
}

impl Shape {
    fn triangles(&self) -> [[V; 3]; 12] {
        let corners: [V; 8] = std::array::from_fn(|bits| {
            (0..3).fold(self.world.translation, |p, i| {
                add_scaled(
                    p,
                    self.edges[i],
                    if bits & (1 << i) == 0 { -1. } else { 1. },
                )
            })
        });
        let faces = [
            [0, 2, 6, 4],
            [1, 5, 7, 3],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 1, 3, 2],
            [4, 6, 7, 5],
        ];
        std::array::from_fn(|i| {
            let face = faces[i / 2];
            let indices = if i % 2 == 0 {
                [face[0], face[1], face[2]]
            } else {
                [face[0], face[2], face[3]]
            };
            indices.map(|j| corners[j])
        })
    }

    fn contains_point(&self, point: V) -> bool {
        let [a, b, c] = self.edges;
        let determinant = dot(a, cross(b, c));
        let delta = sub(point, self.world.translation);
        [cross(b, c), cross(c, a), cross(a, b)]
            .into_iter()
            .all(|axis| dot(delta, axis).abs() <= determinant.abs())
    }

    fn overlaps_sphere(&self, center: V, radius: f32) -> bool {
        self.contains_point(center)
            || self.triangles().iter().any(|&triangle| {
                let delta = sub(center, closest_triangle(center, triangle));
                dot(delta, delta) < radius * radius
            })
    }

    fn sphere_overlap(&self, center: V, radius: f32) -> Option<SphereOverlap> {
        let inside = self.contains_point(center);
        let (position, triangle, distance) = self
            .triangles()
            .into_iter()
            .map(|triangle| {
                let position = closest_triangle(center, triangle);
                let delta = sub(center, position);
                (position, triangle, dot(delta, delta).sqrt())
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        if !distance.is_finite() || (!inside && distance >= radius) {
            return None;
        }
        let normal = if distance > 1e-8 {
            unit(if inside {
                sub(position, center)
            } else {
                sub(center, position)
            })?
        } else {
            let normal = unit(cross(
                sub(triangle[1], triangle[0]),
                sub(triangle[2], triangle[0]),
            ))?;
            if dot(normal, sub(position, self.world.translation)) < 0. {
                normal.map(|v| -v)
            } else {
                normal
            }
        };
        Some(SphereOverlap {
            object: self.spec.object,
            position,
            normal,
            depth: if inside {
                radius + distance
            } else {
                radius - distance
            },
        })
    }

    fn overlaps(&self, other: &Self) -> bool {
        let faces = |e: [V; 3]| [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
        let axes = faces(self.edges)
            .into_iter()
            .chain(faces(other.edges))
            .chain(
                self.edges
                    .into_iter()
                    .flat_map(|a| other.edges.map(|b| cross(a, b))),
            );
        let delta = sub(other.world.translation, self.world.translation);
        for axis in axes {
            let norm = dot(axis, axis).sqrt();
            if norm < 1e-8 {
                continue;
            }
            let radius = |edges: [V; 3]| edges.into_iter().map(|e| dot(e, axis).abs()).sum::<f32>();
            if dot(delta, axis).abs() > radius(self.edges) + radius(other.edges) + 1e-5 * norm {
                return false;
            }
        }
        true
    }
}

/// Static boxes and trigger overlap tracking. Call sync after scene transforms change.
#[derive(Clone, Default)]
pub struct CollisionWorld {
    shapes: Vec<Shape>,
    overlaps: HashSet<(u64, u64)>,
}

impl CollisionWorld {
    /// Shift cached collider geometry into a new local origin frame. Trigger
    /// overlap history is retained, so a shift does not synthesize events.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid collision origin shift".into());
        }
        let mut shapes = self.shapes.clone();
        for shape in &mut shapes {
            (shape.world, shape.inverse) =
                crate::spatial_origin::shifted_transform(shape.world, delta)?;
            shape.bounds = crate::spatial_origin::shifted_bounds(shape.bounds, delta)?;
            if !shape
                .bounds
                .iter()
                .flatten()
                .chain(&shape.world.translation)
                .all(|v| v.is_finite())
            {
                return Err("Collision origin shift overflowed".into());
            }
        }
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        self.shapes = shapes;
        Ok(())
    }

    /// Shift this collision cache and its origin frame together.
    pub fn rebase_origin(
        &mut self,
        origin: &mut gana_core::WorldOrigin,
        observer: [f64; 3],
    ) -> Result<Option<V>, String> {
        let mut next = *origin;
        let Some(delta) = next.rebase_exact(observer)? else {
            return Ok(None);
        };
        self.shift_origin(delta)?;
        *origin = next;
        Ok(Some(delta))
    }

    /// Build a shared start-of-tick broad phase for character boxes.
    pub(crate) fn player_queries<'a>(
        players: impl Iterator<Item = (u64, &'a crate::Character)>,
    ) -> Self {
        let mut shapes: Vec<_> = players
            .map(|(id, character)| {
                let c = character.config;
                let half = [c.radius, c.height * 0.5, c.radius];
                let center = [
                    character.position[0],
                    character.position[1] + half[1],
                    character.position[2],
                ];
                Shape {
                    spec: BoxCollider {
                        object: id,
                        half_extents: half,
                        trigger: false,
                        body: None,
                    },
                    world: Affine {
                        translation: center,
                        ..Affine::default()
                    },
                    inverse: Affine {
                        translation: center.map(|v| -v),
                        ..Affine::default()
                    },
                    normal: Affine::default(),
                    edges: std::array::from_fn(|i| {
                        let mut edge = [0.; 3];
                        edge[i] = half[i];
                        edge
                    }),
                    bounds: [
                        sub(center, half),
                        std::array::from_fn(|i| center[i] + half[i]),
                    ],
                }
            })
            .collect();
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        Self {
            shapes,
            overlaps: HashSet::new(),
        }
    }
    /// Trigger volumes overlapping a world-aligned box.
    pub(crate) fn has_triggers(&self) -> bool {
        self.shapes.iter().any(|shape| shape.spec.trigger)
    }

    /// Return trigger intersection intervals along a straight world-space box movement.
    pub fn sweep_triggers(
        &self,
        center: V,
        half: V,
        displacement: V,
        exclude: Option<u64>,
    ) -> Result<Vec<TriggerSweepHit>, String> {
        if !center.iter().chain(&displacement).all(|v| v.is_finite())
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid trigger sweep".into());
        }
        let end = std::array::from_fn::<_, 3, _>(|i| center[i] + displacement[i]);
        let bounds = [
            std::array::from_fn(|i| center[i].min(end[i]) - half[i]),
            std::array::from_fn(|i| center[i].max(end[i]) + half[i]),
        ];
        if !bounds.iter().flatten().all(|v| v.is_finite()) {
            return Err("Trigger sweep bounds overflow".into());
        }
        let basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let mut hits = Vec::new();
        for shape in self.candidates(bounds) {
            if !shape.spec.trigger || exclude == Some(shape.spec.object) {
                continue;
            }
            let e = shape.edges;
            let faces = [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
            let axes = basis
                .into_iter()
                .chain(faces)
                .chain(basis.into_iter().flat_map(|a| e.map(|b| cross(a, b))));
            let delta = sub(center, shape.world.translation);
            let (mut enter, mut exit) = (0f32, 1f32);
            let mut valid = true;
            for axis in axes {
                let length = dot(axis, axis).sqrt();
                if length < 1e-8 {
                    continue;
                }
                let axis = axis.map(|v| v / length);
                let radius: f32 = (0..3).map(|i| half[i] * axis[i].abs()).sum::<f32>()
                    + e.into_iter().map(|v| dot(v, axis).abs()).sum::<f32>();
                let offset = dot(delta, axis);
                let speed = dot(displacement, axis);
                if speed.abs() < 1e-8 {
                    if offset.abs() > radius {
                        valid = false;
                        break;
                    }
                } else {
                    let a = (-radius - offset) / speed;
                    let b = (radius - offset) / speed;
                    enter = enter.max(a.min(b));
                    exit = exit.min(a.max(b));
                    if enter > exit {
                        valid = false;
                        break;
                    }
                }
            }
            if valid {
                hits.push(TriggerSweepHit {
                    trigger: shape.spec.object,
                    enter,
                    exit,
                });
                if hits.len() > 65_536 {
                    return Err("Too many swept triggers".into());
                }
            }
        }
        hits.sort_by(|a, b| a.enter.total_cmp(&b.enter).then(a.trigger.cmp(&b.trigger)));
        Ok(hits)
    }

    pub(crate) fn trigger_overlaps_box(
        &self,
        center: V,
        half: V,
        other: u64,
    ) -> Result<HashSet<(u64, u64)>, String> {
        if !center.iter().all(|v| v.is_finite())
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid trigger box".into());
        }
        let bounds = [
            sub(center, half),
            std::array::from_fn(|i| center[i] + half[i]),
        ];
        let query = Shape {
            spec: BoxCollider {
                object: other,
                half_extents: half,
                trigger: false,
                body: None,
            },
            world: Affine {
                translation: center,
                ..Default::default()
            },
            inverse: Affine {
                translation: center.map(|v| -v),
                ..Default::default()
            },
            normal: Affine::default(),
            edges: [[half[0], 0., 0.], [0., half[1], 0.], [0., 0., half[2]]],
            bounds,
        };
        Ok(self
            .candidates(bounds)
            .filter(|shape| {
                shape.spec.trigger && shape.spec.object != other && shape.overlaps(&query)
            })
            .map(|shape| (shape.spec.object, other))
            .collect())
    }

    pub(crate) fn dynamic_trigger_overlaps(
        &self,
        dynamic: &CollisionWorld,
    ) -> Result<HashSet<(u64, u64)>, String> {
        let mut overlaps = HashSet::new();
        for body in &dynamic.shapes {
            for trigger in self.candidates(body.bounds) {
                if trigger.spec.trigger && trigger.overlaps(body) {
                    overlaps.insert((trigger.spec.object, body.spec.object));
                    if overlaps.len() > 65_536 {
                        return Err("Too many dynamic trigger overlaps".into());
                    }
                }
            }
        }
        Ok(overlaps)
    }

    pub(crate) fn dynamic_queries(bodies: &crate::BoxDynamics) -> Self {
        let mut shapes: Vec<_> = bodies
            .bodies()
            .map(|body| {
                let world = Affine {
                    translation: body.position,
                    ..Affine::default()
                };
                let inverse = Affine {
                    translation: body.position.map(|v| -v),
                    ..Affine::default()
                };
                let edges = std::array::from_fn(|i| {
                    let mut edge = [0.; 3];
                    edge[i] = body.half_extents[i];
                    edge
                });
                Shape {
                    spec: BoxCollider {
                        object: body.id,
                        half_extents: body.half_extents,
                        trigger: false,
                        body: None,
                    },
                    world,
                    inverse,
                    normal: Affine::default(),
                    edges,
                    bounds: [
                        sub(body.position, body.half_extents),
                        std::array::from_fn(|i| body.position[i] + body.half_extents[i]),
                    ],
                }
            })
            .collect();
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        Self {
            shapes,
            overlaps: HashSet::new(),
        }
    }

    // Shapes are sorted by their minimum X coordinate during sync.
    fn candidates(&self, bounds: [V; 2]) -> impl Iterator<Item = &Shape> {
        self.shapes
            .iter()
            .take_while(move |shape| shape.bounds[0][0] <= bounds[1][0])
            .filter(move |shape| {
                (0..3).all(|axis| {
                    shape.bounds[1][axis] >= bounds[0][axis]
                        && shape.bounds[0][axis] <= bounds[1][axis]
                })
            })
    }

    fn sweep_bounds(center: V, half: V, direction: V, distance: f32) -> [V; 2] {
        let end: V = std::array::from_fn(|i| center[i] + direction[i] * distance);
        [
            std::array::from_fn(|i| center[i].min(end[i]) - half[i]),
            std::array::from_fn(|i| center[i].max(end[i]) + half[i]),
        ]
    }

    pub fn sync(
        &mut self,
        scene: &Scene,
        colliders: &[BoxCollider],
    ) -> Result<Vec<TriggerEvent>, String> {
        if colliders.len() > 4096 {
            return Err("Too many box colliders".into());
        }
        let transforms = scene.world_transforms()?;
        let objects: HashMap<_, _> = scene
            .objects
            .iter()
            .zip(transforms)
            .map(|(o, w)| (o.id, w))
            .collect();
        let mut seen = HashSet::new();
        let mut shapes = Vec::with_capacity(colliders.len());
        for &spec in colliders {
            if !seen.insert(spec.object)
                || spec
                    .half_extents
                    .iter()
                    .any(|v| !(0.001..=1000.).contains(v))
            {
                return Err("Invalid or duplicate box collider".into());
            }
            let world = *objects.get(&spec.object).ok_or("Collider object missing")?;
            let inverse = world.inverse().ok_or("Singular collider transform")?;
            let normal = world
                .normal_transform()
                .ok_or("Invalid collider normal transform")?;
            let edges: [V; 3] =
                std::array::from_fn(|i| world.basis[i].map(|v| v * spec.half_extents[i]));
            let extent: V = std::array::from_fn(|i| edges.iter().map(|e| e[i].abs()).sum());
            let bounds = [
                sub(world.translation, extent),
                std::array::from_fn(|i| world.translation[i] + extent[i]),
            ];
            if !bounds.iter().flatten().all(|v| v.is_finite()) {
                return Err("Collider bounds overflow".into());
            }
            shapes.push(Shape {
                spec,
                world,
                inverse,
                normal,
                edges,
                bounds,
            });
        }
        shapes.sort_by(|a, b| {
            a.bounds[0][0]
                .total_cmp(&b.bounds[0][0])
                .then(a.spec.object.cmp(&b.spec.object))
        });
        let mut overlaps = HashSet::new();
        for (i, a) in shapes.iter().enumerate() {
            for b in &shapes[i + 1..] {
                if b.bounds[0][0] > a.bounds[1][0] {
                    break;
                }
                if !(a.spec.trigger || b.spec.trigger)
                    || (1..3)
                        .any(|k| a.bounds[0][k] > b.bounds[1][k] || b.bounds[0][k] > a.bounds[1][k])
                    || !a.overlaps(b)
                {
                    continue;
                }
                if a.spec.trigger {
                    overlaps.insert((a.spec.object, b.spec.object));
                }
                if b.spec.trigger {
                    overlaps.insert((b.spec.object, a.spec.object));
                }
            }
        }
        let mut events: Vec<_> = overlaps
            .difference(&self.overlaps)
            .map(|&(trigger, other)| TriggerEvent {
                trigger,
                other,
                entered: true,
            })
            .chain(
                self.overlaps
                    .difference(&overlaps)
                    .map(|&(trigger, other)| TriggerEvent {
                        trigger,
                        other,
                        entered: false,
                    }),
            )
            .collect();
        events.sort_by_key(|e| (e.trigger, e.other, e.entered));
        self.shapes = shapes;
        self.overlaps = overlaps;
        Ok(events)
    }

    /// Return whether a sphere penetrates any selected transformed box.
    pub fn overlaps_sphere(
        &self,
        center: V,
        radius: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<bool, String> {
        if !center.iter().all(|v| v.is_finite()) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid sphere overlap".into());
        }
        let bounds = [center.map(|v| v - radius), center.map(|v| v + radius)];
        Ok(self.candidates(bounds).any(|shape| {
            (include_triggers || !shape.spec.trigger)
                && exclude != Some(shape.spec.object)
                && shape.overlaps_sphere(center, radius)
        }))
    }

    /// Return the deepest sphere overlap per box, deepest first.
    pub fn overlap_sphere_all(
        &self,
        center: V,
        radius: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<SphereOverlap>, String> {
        if !center.iter().all(|v| v.is_finite()) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid sphere overlap".into());
        }
        let bounds = [center.map(|v| v - radius), center.map(|v| v + radius)];
        if !bounds.iter().flatten().all(|v| v.is_finite()) {
            return Err("Sphere overlap bounds overflow".into());
        }
        let mut hits: Vec<_> = self
            .candidates(bounds)
            .filter(|shape| {
                (include_triggers || !shape.spec.trigger) && exclude != Some(shape.spec.object)
            })
            .filter_map(|shape| shape.sphere_overlap(center, radius))
            .collect();
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    /// Sweep a sphere against transformed boxes. Initial penetration returns distance zero.
    pub fn cast_sphere(
        &self,
        center: V,
        radius: f32,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<SphereCastHit>, String> {
        self.cast_sphere_impl(
            center,
            radius,
            direction,
            max_distance,
            QueryFilter {
                include_triggers,
                exclude,
            },
            None,
        )
    }

    /// Return the first sphere contact per box in distance and ID order.
    pub fn cast_sphere_all(
        &self,
        center: V,
        radius: f32,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<SphereCastHit>, String> {
        let mut hits = Vec::new();
        self.cast_sphere_impl(
            center,
            radius,
            direction,
            max_distance,
            QueryFilter {
                include_triggers,
                exclude,
            },
            Some(&mut hits),
        )?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_sphere_impl(
        &self,
        center: V,
        radius: f32,
        direction: V,
        max_distance: f32,
        filter: QueryFilter,
        mut hits: Option<&mut Vec<SphereCastHit>>,
    ) -> Result<Option<SphereCastHit>, String> {
        let QueryFilter {
            include_triggers,
            exclude,
        } = filter;
        let length = dot(direction, direction).sqrt();
        if !center.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !(0.001..=1000.).contains(&radius)
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid sphere cast".into());
        }
        let direction = direction.map(|v| v / length);
        let bounds = Self::sweep_bounds(center, [radius; 3], direction, max_distance);
        if !bounds.iter().flatten().all(|v| v.is_finite()) {
            return Err("Sphere cast bounds overflow".into());
        }
        let mut best: Option<SphereCastHit> = None;
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let mut shape_best = None;
            let triangles = shape.triangles();
            if shape.overlaps_sphere(center, radius) {
                let position = triangles
                    .iter()
                    .map(|&t| closest_triangle(center, t))
                    .min_by(|&a, &b| {
                        let distance = |p| dot(sub(center, p), sub(center, p));
                        distance(a).total_cmp(&distance(b))
                    })
                    .unwrap();
                let delta = if shape.contains_point(center) {
                    sub(position, center)
                } else {
                    sub(center, position)
                };
                let normal = unit(delta).unwrap_or(direction.map(|v| -v));
                let hit = SphereCastHit {
                    object: shape.spec.object,
                    center,
                    position,
                    normal,
                    distance: 0.,
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else if best.is_none_or(|h| h.distance > 0. || shape.spec.object < h.object) {
                    best = Some(hit);
                }
                continue;
            }
            for triangle in triangles {
                if let Some((distance, position, normal)) = sweep_triangle(
                    center,
                    direction,
                    radius,
                    triangle,
                    shape_best
                        .or(best)
                        .map_or(max_distance, |h: SphereCastHit| h.distance),
                ) {
                    if shape_best.is_none_or(|h: SphereCastHit| distance < h.distance)
                        && best.is_none_or(|h| {
                            distance < h.distance
                                || (distance == h.distance && shape.spec.object < h.object)
                        })
                    {
                        shape_best = Some(SphereCastHit {
                            object: shape.spec.object,
                            position,
                            normal,
                            distance,
                            center: add_scaled(center, direction, distance),
                        });
                    }
                }
            }
            if let Some(hit) = shape_best {
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    /// Sweep a world-axis-aligned box against the transformed static boxes.
    /// Find the deepest penetration against non-trigger transformed boxes.
    pub fn overlap_box(
        &self,
        center: V,
        half: V,
        exclude: Option<u64>,
    ) -> Result<Option<BoxOverlap>, String> {
        self.overlap_box_impl(center, half, false, exclude, None)
    }

    /// Return the deepest overlap per non-trigger box, deepest first.
    pub fn overlap_box_all(
        &self,
        center: V,
        half: V,
        exclude: Option<u64>,
    ) -> Result<Vec<BoxOverlap>, String> {
        self.overlap_box_all_filtered(center, half, false, exclude)
    }

    /// Return box overlaps, optionally including trigger colliders.
    pub fn overlap_box_all_filtered(
        &self,
        center: V,
        half: V,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<BoxOverlap>, String> {
        let mut hits = Vec::new();
        self.overlap_box_impl(center, half, include_triggers, exclude, Some(&mut hits))?;
        hits.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.object.cmp(&b.object)));
        Ok(hits)
    }

    fn overlap_box_impl(
        &self,
        center: V,
        half: V,
        include_triggers: bool,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<BoxOverlap>>,
    ) -> Result<Option<BoxOverlap>, String> {
        if !center.iter().all(|v| v.is_finite())
            || half.iter().any(|v| !(0.001..=1000.).contains(v))
        {
            return Err("Invalid box overlap".into());
        }
        let basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let bounds = Self::sweep_bounds(center, half, [0.; 3], 0.);
        let mut best: Option<BoxOverlap> = None;
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let e = shape.edges;
            let faces = [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
            let axes = basis
                .into_iter()
                .chain(faces)
                .chain(basis.into_iter().flat_map(|a| e.map(|b| cross(a, b))));
            let delta = sub(center, shape.world.translation);
            let (mut depth, mut normal) = (f32::INFINITY, [0.; 3]);
            for axis in axes {
                let length = dot(axis, axis).sqrt();
                if length < 1e-8 {
                    continue;
                }
                let axis = axis.map(|v| v / length);
                let radius: f32 = (0..3).map(|i| half[i] * axis[i].abs()).sum::<f32>()
                    + e.into_iter().map(|v| dot(v, axis).abs()).sum::<f32>();
                let offset = dot(delta, axis);
                let penetration = radius - offset.abs();
                if penetration < depth {
                    depth = penetration;
                    normal = if offset < 0. { axis.map(|v| -v) } else { axis };
                }
            }
            if depth > 0.
                && best.is_none_or(|h| {
                    depth > h.depth || (depth == h.depth && shape.spec.object < h.object)
                })
            {
                let hit = BoxOverlap {
                    object: shape.spec.object,
                    depth,
                    normal,
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    pub fn cast_box(
        &self,
        center: V,
        half_extents: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<BoxCastHit>, String> {
        self.cast_box_impl(
            center,
            half_extents,
            direction,
            max_distance,
            QueryFilter {
                include_triggers,
                exclude,
            },
            None,
        )
    }

    /// Return the first box contact per collider in distance and ID order.
    pub fn cast_box_all(
        &self,
        center: V,
        half_extents: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<BoxCastHit>, String> {
        let mut hits = Vec::new();
        self.cast_box_impl(
            center,
            half_extents,
            direction,
            max_distance,
            QueryFilter {
                include_triggers,
                exclude,
            },
            Some(&mut hits),
        )?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn cast_box_impl(
        &self,
        center: V,
        half_extents: V,
        direction: V,
        max_distance: f32,
        filter: QueryFilter,
        mut hits: Option<&mut Vec<BoxCastHit>>,
    ) -> Result<Option<BoxCastHit>, String> {
        let QueryFilter {
            include_triggers,
            exclude,
        } = filter;
        let length = dot(direction, direction).sqrt();
        if !center.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || half_extents.iter().any(|v| !(0.001..=1000.).contains(v))
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid box cast".into());
        }
        let direction = direction.map(|v| v / length);
        let unit = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let mut best: Option<BoxCastHit> = None;
        let bounds = Self::sweep_bounds(center, half_extents, direction, max_distance);
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let e = shape.edges;
            let faces = [cross(e[1], e[2]), cross(e[2], e[0]), cross(e[0], e[1])];
            let axes = unit
                .into_iter()
                .chain(faces)
                .chain(unit.into_iter().flat_map(|a| e.map(|b| cross(a, b))));
            let delta = sub(center, shape.world.translation);
            let mut enter = 0f32;
            let mut exit = best.map_or(max_distance, |h| h.distance);
            let mut normal = direction.map(|v| -v);
            let mut contact_normal = normal;
            let mut penetration = f32::INFINITY;
            let mut valid = true;
            for axis in axes {
                let norm = dot(axis, axis).sqrt();
                if norm < 1e-8 {
                    continue;
                }
                let radius = (0..3).map(|i| half_extents[i] * axis[i].abs()).sum::<f32>()
                    + e.into_iter().map(|v| dot(v, axis).abs()).sum::<f32>();
                let d = dot(direction, axis);
                let offset = dot(delta, axis);
                let depth = (radius - offset.abs()) / norm;
                if depth < penetration {
                    penetration = depth;
                    let sign = if offset > 0. {
                        1.
                    } else if offset < 0. || d > 0. {
                        -1.
                    } else {
                        1.
                    };
                    contact_normal = axis.map(|v| v * sign / norm);
                }
                if d.abs() < 1e-8 * norm {
                    if offset.abs() > radius {
                        valid = false;
                        break;
                    }
                    continue;
                }
                let a = (-radius - offset) / d;
                let b = (radius - offset) / d;
                let near = a.min(b);
                if near > enter {
                    enter = near;
                    normal = axis.map(|v| v * if d > 0. { -1. / norm } else { 1. / norm });
                }
                exit = exit.min(a.max(b));
                if enter > exit {
                    valid = false;
                    break;
                }
            }
            if enter == 0. && dot(direction, contact_normal) >= -1e-6 {
                continue;
            }
            if enter == 0. {
                normal = contact_normal;
            }
            if valid
                && best.is_none_or(|h| {
                    enter < h.distance || (enter == h.distance && shape.spec.object < h.object)
                })
            {
                let hit = BoxCastHit {
                    object: shape.spec.object,
                    distance: enter,
                    normal,
                    center: std::array::from_fn(|i| center[i] + direction[i] * enter),
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }

    pub fn raycast(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Option<ColliderHit>, String> {
        self.raycast_impl(
            origin,
            direction,
            max_distance,
            include_triggers,
            exclude,
            None,
        )
    }

    /// Return the first surface hit per box, ordered by distance and object ID.
    pub fn raycast_all(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
    ) -> Result<Vec<ColliderHit>, String> {
        let mut hits = Vec::new();
        self.raycast_impl(
            origin,
            direction,
            max_distance,
            include_triggers,
            exclude,
            Some(&mut hits),
        )?;
        hits.sort_by(|a, b| {
            a.distance
                .total_cmp(&b.distance)
                .then(a.object.cmp(&b.object))
        });
        Ok(hits)
    }

    fn raycast_impl(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        include_triggers: bool,
        exclude: Option<u64>,
        mut hits: Option<&mut Vec<ColliderHit>>,
    ) -> Result<Option<ColliderHit>, String> {
        let length = dot(direction, direction).sqrt();
        if !origin.iter().chain(&direction).all(|v| v.is_finite())
            || !length.is_finite()
            || length < 1e-8
            || !max_distance.is_finite()
            || max_distance < 0.
        {
            return Err("Invalid collider ray".into());
        }
        let direction = direction.map(|v| v / length);
        let mut best: Option<ColliderHit> = None;
        let bounds = Self::sweep_bounds(origin, [0.; 3], direction, max_distance);
        for shape in self.candidates(bounds) {
            if (!include_triggers && shape.spec.trigger) || exclude == Some(shape.spec.object) {
                continue;
            }
            let o = shape.inverse.point(origin);
            let d = shape.inverse.vector(direction);
            let mut enter = 0f32;
            let mut exit = best.map_or(max_distance, |h| h.distance);
            let mut normal = direction.map(|v| -v);
            let mut valid = true;
            for axis in 0..3 {
                let h = shape.spec.half_extents[axis];
                if d[axis].abs() < 1e-10 {
                    if o[axis] < -h || o[axis] > h {
                        valid = false;
                        break;
                    }
                } else {
                    let a = (-h - o[axis]) / d[axis];
                    let b = (h - o[axis]) / d[axis];
                    let near = a.min(b);
                    if near > enter {
                        enter = near;
                        let mut n = [0.; 3];
                        n[axis] = if d[axis] > 0. { -1. } else { 1. };
                        let n = shape.normal.vector(n);
                        let len = dot(n, n).sqrt();
                        normal = n.map(|v| v / len);
                    }
                    exit = exit.min(a.max(b));
                    if enter > exit {
                        valid = false;
                        break;
                    }
                }
            }
            if valid
                && best.is_none_or(|h| {
                    enter < h.distance || (enter == h.distance && shape.spec.object < h.object)
                })
            {
                let hit = ColliderHit {
                    object: shape.spec.object,
                    distance: enter,
                    normal,
                    position: std::array::from_fn(|i| origin[i] + direction[i] * enter),
                };
                if let Some(hits) = hits.as_deref_mut() {
                    hits.push(hit);
                } else {
                    best = Some(hit);
                }
            }
        }
        Ok(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_core::{SceneObject, Transform};

    #[test]
    fn sphere_triangle_overlap_handles_faces_edges_and_vertices() {
        let triangle = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        for (center, expected_normal) in [
            ([0.25, 0.25, 0.1], [0., 0., 1.]),
            ([0.5, -0.1, 0.], [0., -1., 0.]),
            ([-0.1, 0., 0.], [-1., 0., 0.]),
        ] {
            let (depth, _, normal) = sphere_triangle_overlap(center, 0.2, triangle).unwrap();
            assert!((depth - 0.1).abs() < 1e-5);
            assert!(normal
                .iter()
                .zip(expected_normal)
                .all(|(a, b)| (a - b).abs() < 1e-5));
        }
        assert!(sphere_triangle_overlap([0.25, 0.25, 0.2], 0.2, triangle).is_none());
        assert!(sphere_triangle_overlap([0.; 3], 0.2, [[0.; 3]; 3]).is_none());
        assert_eq!(
            sphere_triangle_overlap([0.25, 0.25, 0.], 0.2, triangle)
                .unwrap()
                .2,
            [0., 0., 1.]
        );
    }

    fn scene() -> Scene {
        let mut scene = Scene::default();
        for (id, x) in [(1, 0.), (2, 1.5), (3, 8.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        scene
    }

    #[test]
    fn collision_rebase_preserves_queries_and_trigger_history() {
        let mut scene = scene();
        scene.objects[0].transform.scale = [2., 1., 0.75];
        scene.objects[0].transform.rotation[1] = 30.;
        let specs = [
            BoxCollider {
                object: 1,
                half_extents: [1.; 3],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
        ];
        let mut world = CollisionWorld::default();
        world.sync(&scene, &specs).unwrap();
        let history = world.overlaps.clone();
        let ray = world
            .raycast([8., 0., -4.], [0., 0., 1.], 10., false, None)
            .unwrap()
            .unwrap();
        let mut origin = gana_core::WorldOrigin::new(1024., 2048.).unwrap();
        let shift = world
            .rebase_origin(&mut origin, [5000., 0., 0.])
            .unwrap()
            .unwrap();
        let moved = world
            .raycast(sub([8., 0., -4.], shift), [0., 0., 1.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(ray.object, moved.object);
        assert!((ray.distance - moved.distance).abs() < 1e-4);
        assert_eq!(ray.normal, moved.normal);
        assert_eq!(world.overlaps, history);
        let before = origin;
        assert!(world.shift_origin([f32::NAN, 0., 0.]).is_err());
        assert_eq!(origin, before);
        assert_eq!(
            world
                .raycast(sub([8., 0., -4.], shift), [0., 0., 1.], 10., false, None)
                .unwrap(),
            Some(moved)
        );
    }

    #[test]
    fn box_rays_and_trigger_transitions_follow_transforms() {
        let mut scene = scene();
        scene.objects[0].transform.scale = [2., 1., 1.];
        scene.objects[0].transform.rotation[1] = 30.;
        let specs = [
            BoxCollider {
                object: 1,
                half_extents: [1.; 3],
                trigger: true,
                body: None,
            },
            BoxCollider {
                object: 2,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
            BoxCollider {
                object: 3,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            },
        ];
        let mut world = CollisionWorld::default();
        assert_eq!(
            world.sync(&scene, &specs).unwrap(),
            vec![TriggerEvent {
                trigger: 1,
                other: 2,
                entered: true
            }]
        );
        assert!(world.sync(&scene, &specs).unwrap().is_empty());
        let hit = world
            .raycast([8., 0., -4.], [0., 0., 2.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 3);
        assert!((hit.distance - 3.5).abs() < 0.001);
        assert_eq!(hit.normal, [0., 0., -1.]);
        assert!(world
            .raycast([0., 0., -4.], [0., 0., 1.], 8., false, None)
            .unwrap()
            .is_none());
        assert_eq!(
            world
                .raycast([0., 0., -4.], [0., 0., 1.], 8., true, None)
                .unwrap()
                .unwrap()
                .object,
            1
        );
        scene.objects[1].transform.position[0] = 20.;
        assert_eq!(
            world.sync(&scene, &specs).unwrap(),
            vec![TriggerEvent {
                trigger: 1,
                other: 2,
                entered: false
            }]
        );
        assert!(world.sync(&scene, &[specs[0], specs[0]]).is_err());
        assert!(world.raycast([0.; 3], [0.; 3], 1., true, None).is_err());
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn trigger_sweep_benchmark() {
        use std::hint::black_box;
        let mut scene = Scene::default();
        let mut specs = Vec::new();
        for i in 0..1024 {
            let id = i + 1;
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Zone {id}"),
                transform: Transform {
                    position: [(i % 32) as f32 * 3., 0., (i / 32) as f32 * 3.],
                    ..Default::default()
                },
            });
            specs.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: true,
                body: None,
            });
        }
        let mut world = CollisionWorld::default();
        world.sync(&scene, &specs).unwrap();
        for (label, delta) in [("short", [2., 0., 0.]), ("diagonal", [90., 0., 90.])] {
            let start = std::time::Instant::now();
            for _ in 0..1000 {
                black_box(
                    world
                        .sweep_triggers(black_box([-1., 0., -1.]), [0.25; 3], delta, None)
                        .unwrap(),
                );
            }
            println!(
                "{label}: {:.3} ms/query for 1024 triggers",
                start.elapsed().as_secs_f64()
            );
        }
    }

    #[test]
    fn trigger_sweeps_report_ordered_intervals_for_transformed_volumes() {
        let mut scene = scene();
        scene.objects[0].transform.rotation[1] = 45.;
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[
                    BoxCollider {
                        object: 1,
                        half_extents: [1., 1., 0.25],
                        trigger: true,
                        body: None,
                    },
                    BoxCollider {
                        object: 2,
                        half_extents: [0.25; 3],
                        trigger: true,
                        body: None,
                    },
                    BoxCollider {
                        object: 3,
                        half_extents: [0.5; 3],
                        trigger: false,
                        body: None,
                    },
                ],
            )
            .unwrap();
        let hits = world
            .sweep_triggers([-3., 0., 0.], [0.1; 3], [6., 0., 0.], None)
            .unwrap();
        assert_eq!(
            hits.iter().map(|h| h.trigger).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert!(hits[0].enter < 0.5 && hits[0].exit > 0.5);
        assert!(hits[1].enter > 0.6 && hits[1].exit < 1.);
        assert_eq!(
            world
                .sweep_triggers([-3., 0., 0.], [0.1; 3], [6., 0., 0.], Some(1))
                .unwrap()
                .len(),
            1
        );
        assert!(world
            .sweep_triggers([0.; 3], [0.; 3], [1.; 3], None)
            .is_err());
        assert!(world
            .sweep_triggers([0.; 3], [0.1; 3], [f32::NAN; 3], None)
            .is_err());
    }

    #[test]
    fn box_overlap_respects_rotated_boxes_triggers_and_exclusion() {
        let mut scene = scene();
        scene.objects[0].transform.rotation[1] = 45.;
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[
                    BoxCollider {
                        object: 1,
                        half_extents: [1.; 3],
                        trigger: false,
                        body: None,
                    },
                    BoxCollider {
                        object: 2,
                        half_extents: [1.; 3],
                        trigger: true,
                        body: None,
                    },
                ],
            )
            .unwrap();
        let hit = world
            .overlap_box([0., 1.25, 0.], [0.5; 3], None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 1);
        assert!((hit.depth - 0.25).abs() < 0.001 && hit.normal[1] > 0.999);
        assert!(world
            .overlap_box([0., 1.25, 0.], [0.5; 3], Some(1))
            .unwrap()
            .is_none());
        assert!(world.overlap_box([0.; 3], [f32::NAN; 3], None).is_err());
    }

    #[test]
    fn sphere_cast_contacts_faces_edges_and_corners() {
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene(),
                &[BoxCollider {
                    object: 1,
                    half_extents: [1.; 3],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let face = world
            .cast_sphere([-4., 0., 0.], 0.5, [2., 0., 0.], 5., false, None)
            .unwrap()
            .unwrap();
        assert!((face.distance - 2.5).abs() < 1e-4);
        assert_eq!(face.normal, [-1., 0., 0.]);
        assert_eq!(face.position, [-1., 0., 0.]);
        let edge = world
            .cast_sphere([-4., 1.3, 0.], 0.5, [1., 0., 0.], 5., false, None)
            .unwrap()
            .unwrap();
        assert!((edge.distance - 2.6).abs() < 1e-4);
        assert!((edge.normal[1] - 0.6).abs() < 1e-4);
        let corner = world
            .cast_sphere([-4., 1.3, 1.3], 0.5, [1., 0., 0.], 5., false, None)
            .unwrap()
            .unwrap();
        assert!((corner.distance - (3. - 0.07_f32.sqrt())).abs() < 1e-4);
        assert!(world
            .cast_sphere([-4., 1.4, 1.4], 0.5, [1., 0., 0.], 5., false, None)
            .unwrap()
            .is_none());
        let overlap = world
            .cast_sphere([0.; 3], 0.5, [1., 0., 0.], 5., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(overlap.distance, 0.);
        assert!(world
            .cast_sphere([-4., 0., 0.], 0., [1., 0., 0.], 5., false, None)
            .is_err());
        assert!(world
            .cast_sphere([-4., 0., 0.], 0.5, [1., 0., 0.], 5., false, Some(1))
            .unwrap()
            .is_none());
    }

    #[test]
    fn sphere_cast_respects_transforms_and_triggers() {
        let mut scene = scene();
        scene.objects[0].transform.scale = [2., 1., 1.];
        scene.objects[0].transform.rotation[1] = 90.;
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [1.; 3],
                    trigger: true,
                    body: None,
                }],
            )
            .unwrap();
        assert!(world
            .cast_sphere([0., 0., -5.], 0.5, [0., 0., 1.], 10., false, None)
            .unwrap()
            .is_none());
        let hit = world
            .cast_sphere([0., 0., -5.], 0.5, [0., 0., 1.], 10., true, None)
            .unwrap()
            .unwrap();
        assert!((hit.distance - 2.5).abs() < 1e-4);
        assert!(hit.normal[2] < -0.999);
    }

    #[test]
    fn swept_boxes_hit_at_the_first_contact() {
        let scene = scene();
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 3,
                    half_extents: [0.5; 3],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let hit = world
            .cast_box([4., 0., 0.], [0.5; 3], [2., 0., 0.], 10., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 3);
        assert!((hit.distance - 3.).abs() < 0.001);
        assert_eq!(hit.center, [7., 0., 0.]);
        assert_eq!(hit.normal, [-1., 0., 0.]);
        assert!(world
            .cast_box([4., 2., 0.], [0.5; 3], [1., 0., 0.], 10., false, None)
            .unwrap()
            .is_none());
        assert!(world
            .cast_box([4., 0., 0.], [0.; 3], [1., 0., 0.], 10., false, None)
            .is_err());
        assert!(world
            .cast_box([4., 0., 0.], [0.5; 3], [1., 0., 0.], 10., false, Some(3))
            .unwrap()
            .is_none());
    }

    #[test]
    fn query_bounds_include_touching_rotated_boxes_and_skip_distant_shapes() {
        let mut scene = scene();
        scene.objects[1].transform.rotation[1] = 45.;
        let specs: Vec<_> = (1..=3)
            .map(|object| BoxCollider {
                object,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            })
            .collect();
        let mut world = CollisionWorld::default();
        world.sync(&scene, &specs).unwrap();
        let bounds = CollisionWorld::sweep_bounds([1.5, 0., -2.], [0.; 3], [0., 0., 1.], 4.);
        let ids: Vec<_> = world
            .candidates(bounds)
            .map(|shape| shape.spec.object)
            .collect();
        assert_eq!(ids, vec![2]);
        let hit = world
            .raycast([1.5, 0., -2.], [0., 0., 1.], 4., false, None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.object, 2);
        assert!(hit.distance < 2.);
        assert_eq!(
            world
                .cast_box([8., 0., -3.], [0.5; 3], [0., 0., 1.], 4., false, None)
                .unwrap()
                .unwrap()
                .object,
            3
        );
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn collision_broadphase_benchmark() {
        let mut scene = Scene::default();
        let mut specs = Vec::new();
        for id in 1..=4096 {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Box {id}"),
                transform: Transform {
                    position: [id as f32 * 3., 0., 0.],
                    ..Default::default()
                },
            });
            specs.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: true,
                body: None,
            });
        }
        let mut world = CollisionWorld::default();
        let start = std::time::Instant::now();
        for _ in 0..20 {
            assert!(world.sync(&scene, &specs).unwrap().is_empty());
        }
        println!(
            "4096 separated box triggers, mean sync: {:?}",
            start.elapsed() / 20
        );
    }
}
