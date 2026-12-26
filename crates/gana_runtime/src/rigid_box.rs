//! Oriented rigid-box primitives. These are independent of the translational box solver.

use gana_core::Rotation;
use std::collections::BTreeMap;

type V = [f32; 3];

fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}

fn scale(a: V, s: f32) -> V {
    a.map(|v| v * s)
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

fn bounded(v: V, limit: f32) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= limit)
}

fn unit(v: V) -> Result<V, String> {
    let length = dot(v, v).sqrt();
    if !length.is_finite() || length < 1e-8 {
        return Err("Invalid direction".into());
    }
    Ok(scale(v, 1. / length))
}

// Closest points of two closed segments, including parallel and short edges.
fn segment_witnesses(a: V, b: V, c: V, d: V) -> (V, V) {
    let difference =
        |x: V, y: V| -> [f64; 3] { std::array::from_fn(|i| f64::from(x[i]) - f64::from(y[i])) };
    let product = |x: [f64; 3], y: [f64; 3]| -> f64 { (0..3).map(|i| x[i] * y[i]).sum() };
    let u = difference(b, a);
    let v = difference(d, c);
    let w = difference(a, c);
    let uu = product(u, u);
    let vv = product(v, v);
    let uv = product(u, v);
    let uw = product(u, w);
    let vw = product(v, w);
    let (s, t) = if uu <= 1e-24 && vv <= 1e-24 {
        (0., 0.)
    } else if uu <= 1e-24 {
        (0., (vw / vv).clamp(0., 1.))
    } else if vv <= 1e-24 {
        ((-uw / uu).clamp(0., 1.), 0.)
    } else {
        let determinant = uu * vv - uv * uv;
        let mut s = if determinant > 1e-14 * uu * vv {
            ((uv * vw - vv * uw) / determinant).clamp(0., 1.)
        } else {
            0.
        };
        let mut t = (uv * s + vw) / vv;
        if t < 0. {
            t = 0.;
            s = (-uw / uu).clamp(0., 1.);
        } else if t > 1. {
            t = 1.;
            s = ((uv - uw) / uu).clamp(0., 1.);
        }
        (s, t)
    };
    (
        std::array::from_fn(|i| (f64::from(a[i]) + u[i] * s) as f32),
        std::array::from_fn(|i| (f64::from(c[i]) + v[i] * t) as f32),
    )
}

// Closest points between a segment and an axis-aligned box. The squared
// distance is quadratic between crossings of the six box planes.
fn segment_box_witness(start: [f64; 3], end: [f64; 3], half: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let dir: [f64; 3] = std::array::from_fn(|i| end[i] - start[i]);
    let mut cuts = [0.; 8];
    cuts[1] = 1.;
    let mut n = 2;
    for i in 0..3 {
        if dir[i] != 0. {
            for face in [-half[i], half[i]] {
                let t = (face - start[i]) / dir[i];
                if t > 0. && t < 1. {
                    cuts[n] = t;
                    n += 1;
                }
            }
        }
    }
    cuts[..n].sort_by(f64::total_cmp);
    let mut best = (f64::INFINITY, [0.; 3], [0.; 3]);
    for pair in cuts[..n].windows(2) {
        let mid = (pair[0] + pair[1]) * 0.5;
        let (mut a, mut b) = (0., 0.);
        for i in 0..3 {
            let q = start[i] + dir[i] * mid;
            let face = q.clamp(-half[i], half[i]);
            if q != face {
                a += dir[i] * dir[i];
                b += (start[i] - face) * dir[i];
            }
        }
        let t = if a > 0. {
            (-b / a).clamp(pair[0], pair[1])
        } else {
            mid
        };
        let segment: [f64; 3] = std::array::from_fn(|i| start[i] + dir[i] * t);
        let point: [f64; 3] = std::array::from_fn(|i| segment[i].clamp(-half[i], half[i]));
        let distance = (0..3).map(|i| (segment[i] - point[i]).powi(2)).sum();
        if distance < best.0 {
            best = (distance, segment, point);
        }
    }
    (best.1, best.2)
}

/// Separating-axis contact. The normal points from the second box toward the first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxContact {
    pub normal: [f32; 3],
    pub penetration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxSweepHit {
    /// Seconds from the start of the sweep.
    pub time: f32,
    /// Normal from the second box toward the first.
    pub normal: [f32; 3],
}

/// Conservative time-of-impact estimate for constant linear and angular velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxMotionHit {
    pub time: f32,
    pub normal: [f32; 3],
    pub initial_overlap: bool,
}

/// A sweep hit with a representative world-space contact point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxMotionContact {
    pub hit: BoxMotionHit,
    pub point: [f32; 3],
}

/// A bounded contact patch for two overlapping oriented boxes.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxManifold {
    pub contact: BoxContact,
    pub points: Vec<[f32; 3]>,
}

/// Current contact patch for an ordered pair of world bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldRigidBoxContact {
    pub first: u64,
    pub second: u64,
    /// Normal points from the second body toward the first.
    pub manifold: BoxManifold,
}

/// Source of a sampled rigid contact patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RigidDebugContactSource {
    Body,
    Terrain,
    Mesh,
}

/// Read-only contact geometry for physics inspection.
#[derive(Clone, Debug, PartialEq)]
pub struct RigidDebugContact {
    pub first: u64,
    pub second: u64,
    pub source: RigidDebugContactSource,
    pub normal: [f32; 3],
    pub penetration: f32,
    pub points: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigidDebugSnapshot {
    pub contacts: Vec<RigidDebugContact>,
    pub total_contacts: usize,
    pub kinetic_energy: RigidKineticEnergy,
}

/// Kinetic energy in world units, excluding gravitational potential energy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RigidKineticEnergy {
    pub linear: f64,
    pub angular: f64,
}

/// Work performed by a successful discrete world step. Counts are summed over
/// substeps; contact solves also include repeated solver iterations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigidStepStats {
    pub substeps: usize,
    pub candidate_pairs: usize,
    pub manifold_solves: usize,
    pub contact_point_solves: usize,
    /// Center-distance limit projections across solver passes.
    pub distance_limit_solves: usize,
    /// Terrain patches and points processed across solver iterations.
    pub terrain_manifold_solves: usize,
    pub terrain_contact_point_solves: usize,
    pub terrain_sweeps: usize,
    pub terrain_sweep_hits: usize,
    /// Remaining motion advanced discretely because the box was rotating.
    pub terrain_sweep_rotation_fallbacks: usize,
    /// Sweep iteration budgets exhausted with motion still remaining.
    pub terrain_sweep_budget_exhaustions: usize,
    /// Heightfield contact queries, including refreshes after position correction.
    pub terrain_contact_queries: usize,
    pub terrain_contact_refreshes: usize,
    /// Equivalent counters for opt-in static triangle mesh collision.
    pub mesh_manifold_solves: usize,
    pub mesh_contact_point_solves: usize,
    pub mesh_sweeps: usize,
    pub mesh_sweep_hits: usize,
    pub mesh_sweep_rotation_fallbacks: usize,
    pub mesh_sweep_budget_exhaustions: usize,
    pub mesh_contact_queries: usize,
    pub mesh_contact_refreshes: usize,
}

impl RigidStepStats {
    /// Combine work counters from successive successful steps.
    pub fn accumulate(&mut self, other: Self) {
        self.substeps += other.substeps;
        self.candidate_pairs += other.candidate_pairs;
        self.manifold_solves += other.manifold_solves;
        self.contact_point_solves += other.contact_point_solves;
        self.distance_limit_solves += other.distance_limit_solves;
        self.terrain_manifold_solves += other.terrain_manifold_solves;
        self.terrain_contact_point_solves += other.terrain_contact_point_solves;
        self.terrain_sweeps += other.terrain_sweeps;
        self.terrain_sweep_hits += other.terrain_sweep_hits;
        self.terrain_sweep_rotation_fallbacks += other.terrain_sweep_rotation_fallbacks;
        self.terrain_sweep_budget_exhaustions += other.terrain_sweep_budget_exhaustions;
        self.terrain_contact_queries += other.terrain_contact_queries;
        self.terrain_contact_refreshes += other.terrain_contact_refreshes;
        self.mesh_manifold_solves += other.mesh_manifold_solves;
        self.mesh_contact_point_solves += other.mesh_contact_point_solves;
        self.mesh_sweeps += other.mesh_sweeps;
        self.mesh_sweep_hits += other.mesh_sweep_hits;
        self.mesh_sweep_rotation_fallbacks += other.mesh_sweep_rotation_fallbacks;
        self.mesh_sweep_budget_exhaustions += other.mesh_sweep_budget_exhaustions;
        self.mesh_contact_queries += other.mesh_contact_queries;
        self.mesh_contact_refreshes += other.mesh_contact_refreshes;
    }
}

/// Collision groups for solid rigid-body pairs. Both masks must accept the
/// other body's membership for the solver and contact snapshots to include it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RigidCollisionFilter {
    pub membership: u32,
    pub mask: u32,
}

impl Default for RigidCollisionFilter {
    fn default() -> Self {
        Self {
            membership: u32::MAX,
            mask: u32::MAX,
        }
    }
}

impl RigidCollisionFilter {
    fn allows(self, other: Self) -> bool {
        self.membership & other.mask != 0 && other.membership & self.mask != 0
    }
}

impl RigidKineticEnergy {
    pub fn total(self) -> f64 {
        self.linear + self.angular
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigidContactTransition {
    Began(u64, u64),
    Ended(u64, u64),
}

/// Tracks overlap transitions between caller-selected world snapshots.
/// Contacts that begin and end between samples are not reported.
#[derive(Clone, Debug, Default)]
pub struct RigidContactTracker {
    pairs: std::collections::BTreeSet<(u64, u64)>,
}

impl RigidContactTracker {
    pub fn sample(&mut self, world: &RigidBoxWorld) -> Vec<RigidContactTransition> {
        let next: std::collections::BTreeSet<_> = world
            .candidates()
            .into_iter()
            .filter_map(|(a, b)| {
                let first = &world.bodies[a];
                let second = &world.bodies[b];
                first
                    .body
                    .overlap(&second.body)
                    .map(|_| (first.id, second.id))
            })
            .collect();
        self.update(next)
    }

    /// Sample body pairs and static surface overlaps together. Failed queries
    /// leave the previous sample intact. Transient sweep hits can occur between samples.
    pub fn sample_with_static_surfaces(
        &mut self,
        world: &RigidBoxWorld,
        surfaces: RigidStaticSurfaces<'_>,
    ) -> Result<Vec<RigidContactTransition>, String> {
        let mut next: std::collections::BTreeSet<_> = world
            .contacts()
            .into_iter()
            .map(|contact| (contact.first, contact.second))
            .collect();
        let mut stats = RigidStepStats::default();
        for entry in &world.bodies {
            if entry.fixed || !entry.filter.allows(RigidCollisionFilter::default()) {
                continue;
            }
            for (_, contact) in surfaces.contacts(&entry.body, entry.id, &mut stats, false)? {
                next.insert((entry.id.min(contact.object), entry.id.max(contact.object)));
            }
        }
        Ok(self.update(next))
    }

    fn update(
        &mut self,
        next: std::collections::BTreeSet<(u64, u64)>,
    ) -> Vec<RigidContactTransition> {
        let mut events = Vec::new();
        for &(a, b) in self.pairs.union(&next) {
            if !self.pairs.contains(&(a, b)) {
                events.push(RigidContactTransition::Began(a, b));
            } else if !next.contains(&(a, b)) {
                events.push(RigidContactTransition::Ended(a, b));
            }
        }
        self.pairs = next;
        events
    }
}

/// Witness points on two separated boxes, in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxClosestPoints {
    pub on_self: [f32; 3],
    pub on_other: [f32; 3],
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxRayHit {
    pub distance: f32,
    pub normal: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBoxRayHit {
    pub body: u64,
    pub hit: BoxRayHit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBoxSweepHit {
    pub body: u64,
    pub hit: BoxSweepHit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldSphereSweepHit {
    pub body: u64,
    pub hit: BoxSphereSweepHit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldCapsuleSweepHit {
    pub body: u64,
    pub hit: BoxCapsuleSweepHit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCapsuleSweepHit {
    pub time: f32,
    pub point: [f32; 3],
    /// Normal from the box toward the capsule axis.
    pub normal: [f32; 3],
}

/// Contact between a capsule and a box. The normal points toward the capsule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxCapsuleContact {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub penetration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldCapsuleContact {
    pub body: u64,
    pub contact: BoxCapsuleContact,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBoxMotionHit {
    pub body: u64,
    pub hit: BoxMotionHit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBoxMotionContact {
    pub body: u64,
    pub contact: BoxMotionContact,
}

/// Contact with a sphere. The normal points outward from the box toward the sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxSphereContact {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub penetration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxSphereSweepHit {
    pub time: f32,
    pub point: [f32; 3],
    /// Normal from the box toward the sphere.
    pub normal: [f32; 3],
}

/// A freely rotating uniform solid box. Angular momentum is stored in world space.
/// Collision detection and contact impulses are explicit operations.
#[derive(Clone, Debug, PartialEq)]
pub struct RigidBox {
    position: V,
    velocity: V,
    rotation: Rotation,
    angular_momentum: V,
    half_extents: V,
    mass: f32,
}

impl RigidBox {
    pub fn new(
        position: V,
        half_extents: V,
        mass: f32,
        rotation: Rotation,
    ) -> Result<Self, String> {
        if !bounded(position, 1e6)
            || half_extents.iter().any(|v| !(0.001..=1000.).contains(v))
            || !(0.001..=1e6).contains(&mass)
        {
            return Err("Invalid rigid box".into());
        }
        Ok(Self {
            position,
            velocity: [0.; 3],
            rotation,
            angular_momentum: [0.; 3],
            half_extents,
            mass,
        })
    }

    pub fn position(&self) -> V {
        self.position
    }

    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    pub fn half_extents(&self) -> V {
        self.half_extents
    }

    pub fn velocity(&self) -> V {
        self.velocity
    }

    pub fn angular_momentum(&self) -> V {
        self.angular_momentum
    }

    fn inertia(&self) -> V {
        let [x, y, z] = self.half_extents;
        scale(
            [y * y + z * z, x * x + z * z, x * x + y * y],
            self.mass / 3.,
        )
    }

    fn inertia_world(&self, v: V, inverse: bool, rotation: Rotation) -> V {
        let local = rotation.inverse().rotate_vector(v);
        let inertia = self.inertia();
        let result = std::array::from_fn(|i| {
            if inverse {
                local[i] / inertia[i]
            } else {
                local[i] * inertia[i]
            }
        });
        rotation.rotate_vector(result)
    }

    pub fn angular_velocity(&self) -> V {
        self.inertia_world(self.angular_momentum, true, self.rotation)
    }

    pub fn kinetic_energy(&self) -> RigidKineticEnergy {
        let dot64 = |a: V, b: V| -> f64 { (0..3).map(|i| f64::from(a[i]) * f64::from(b[i])).sum() };
        RigidKineticEnergy {
            linear: 0.5 * f64::from(self.mass) * dot64(self.velocity, self.velocity),
            angular: (0.5 * dot64(self.angular_velocity(), self.angular_momentum)).max(0.),
        }
    }

    pub fn set_velocity(&mut self, velocity: V) -> Result<(), String> {
        if !bounded(velocity, 1e4) {
            return Err("Invalid rigid box velocity".into());
        }
        self.velocity = velocity;
        Ok(())
    }

    pub fn set_angular_velocity(&mut self, velocity: V) -> Result<(), String> {
        if !bounded(velocity, 1000.) {
            return Err("Invalid angular velocity".into());
        }
        let momentum = self.inertia_world(velocity, false, self.rotation);
        if !bounded(momentum, 1e16) {
            return Err("Invalid angular momentum".into());
        }
        self.angular_momentum = momentum;
        Ok(())
    }

    /// Apply a world-space impulse at a world-space point.
    pub fn apply_impulse_at(&mut self, point: V, impulse: V) -> Result<(), String> {
        if !bounded(point, 1e6) || !bounded(impulse, 1e10) {
            return Err("Invalid rigid box impulse".into());
        }
        let velocity = add(self.velocity, scale(impulse, 1. / self.mass));
        let momentum = add(
            self.angular_momentum,
            cross(sub(point, self.position), impulse),
        );
        let angular = self.inertia_world(momentum, true, self.rotation);
        if !bounded(velocity, 1e4) || !bounded(momentum, 1e16) || !bounded(angular, 1000.) {
            return Err("Rigid box impulse exceeds limits".into());
        }
        self.velocity = velocity;
        self.angular_momentum = momentum;
        Ok(())
    }

    /// Apply a world-space angular impulse about the center of mass.
    pub fn apply_angular_impulse(&mut self, impulse: V) -> Result<(), String> {
        if !bounded(impulse, 1e16) {
            return Err("Invalid angular impulse".into());
        }
        let momentum = add(self.angular_momentum, impulse);
        let omega = self.inertia_world(momentum, true, self.rotation);
        if !bounded(momentum, 1e16) || !bounded(omega, 1000.) {
            return Err("Angular impulse exceeds limits".into());
        }
        self.angular_momentum = momentum;
        Ok(())
    }

    /// Advance free motion with a midpoint angular velocity and conserved world momentum.
    pub fn advance(&mut self, dt: f32) -> Result<(), String> {
        if !(0. ..=1.).contains(&dt) {
            return Err("Invalid rigid box timestep".into());
        }
        let position = add(self.position, scale(self.velocity, dt));
        if !bounded(position, 1e6) {
            return Err("Rigid box motion exceeds limits".into());
        }
        let mid_omega = self.midpoint_angular_velocity(dt)?;
        let rotation = self.rotation.advance_world(mid_omega, dt)?;
        self.position = position;
        self.rotation = rotation;
        Ok(())
    }

    fn axes(&self) -> [V; 3] {
        [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|axis| self.rotation.rotate_vector(axis))
    }

    fn radius_on(&self, axis: V, axes: [V; 3]) -> f32 {
        (0..3)
            .map(|i| self.half_extents[i] * dot(axis, axes[i]).abs())
            .sum()
    }

    /// World-aligned bounds enclosing the rotated box.
    pub fn bounds(&self) -> (V, V) {
        let axes = self.axes();
        let extent: V = std::array::from_fn(|row| {
            (0..3)
                .map(|i| self.half_extents[i] * axes[i][row].abs())
                .sum()
        });
        (sub(self.position, extent), add(self.position, extent))
    }

    /// Closest point in the solid box. Interior points are returned unchanged.
    pub fn closest_point(&self, point: V) -> Result<V, String> {
        if !bounded(point, 1e6) {
            return Err("Invalid point".into());
        }
        Ok(self.closest_point_unchecked(point))
    }

    fn closest_point_unchecked(&self, point: V) -> V {
        let local = self
            .rotation
            .inverse()
            .rotate_vector(sub(point, self.position));
        let clamped =
            std::array::from_fn(|i| local[i].clamp(-self.half_extents[i], self.half_extents[i]));
        add(self.position, self.rotation.rotate_vector(clamped))
    }

    /// Find closest surface witnesses for separated boxes. Overlapping or
    /// touching boxes return None and can be inspected with `manifold`.
    pub fn closest_box_points(&self, other: &Self) -> Option<BoxClosestPoints> {
        if self.overlap(other).is_some() {
            return None;
        }
        let a = self.corners();
        let b = other.corners();
        let mut best = BoxClosestPoints {
            on_self: a[0],
            on_other: b[0],
            distance: f32::INFINITY,
        };
        let mut consider = |on_self: V, on_other: V| {
            let delta = sub(on_self, on_other);
            let distance = dot(delta, delta).sqrt();
            if distance < best.distance {
                best = BoxClosestPoints {
                    on_self,
                    on_other,
                    distance,
                };
            }
        };
        for p in a {
            consider(p, other.closest_point_unchecked(p));
        }
        for p in b {
            consider(self.closest_point_unchecked(p), p);
        }
        for i in 0..8 {
            for axis_a in 0..3 {
                if i & (1 << axis_a) != 0 {
                    continue;
                }
                for j in 0..8 {
                    for axis_b in 0..3 {
                        if j & (1 << axis_b) != 0 {
                            continue;
                        }
                        let (p, q) = segment_witnesses(
                            a[i],
                            a[i | (1 << axis_a)],
                            b[j],
                            b[j | (1 << axis_b)],
                        );
                        consider(p, q);
                    }
                }
            }
        }
        Some(best)
    }

    /// Test a sphere against the oriented box, including centers inside the box.
    pub fn sphere_contact(
        &self,
        center: V,
        radius: f32,
    ) -> Result<Option<BoxSphereContact>, String> {
        if !bounded(center, 1e6) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid sphere".into());
        }
        let local = self
            .rotation
            .inverse()
            .rotate_vector(sub(center, self.position));
        let nearest: V =
            std::array::from_fn(|i| local[i].clamp(-self.half_extents[i], self.half_extents[i]));
        let delta = sub(local, nearest);
        let distance = dot(delta, delta).sqrt();
        if distance > radius {
            return Ok(None);
        }
        let (point, normal, penetration) = if distance > 1e-6 {
            (nearest, scale(delta, 1. / distance), radius - distance)
        } else {
            let axis = (0..3)
                .min_by(|&a, &b| {
                    (self.half_extents[a] - local[a].abs())
                        .total_cmp(&(self.half_extents[b] - local[b].abs()))
                })
                .unwrap();
            let mut point = nearest;
            let mut normal = [0.; 3];
            normal[axis] = if local[axis] < 0. { -1. } else { 1. };
            point[axis] = normal[axis] * self.half_extents[axis];
            (
                point,
                normal,
                radius + self.half_extents[axis] - local[axis].abs(),
            )
        };
        Ok(Some(BoxSphereContact {
            point: add(self.position, self.rotation.rotate_vector(point)),
            normal: self.rotation.rotate_vector(normal),
            penetration,
        }))
    }

    /// Contact with a world-space capsule. Touching has zero penetration.
    pub fn capsule_contact(
        &self,
        start: V,
        end: V,
        radius: f32,
    ) -> Result<Option<BoxCapsuleContact>, String> {
        if !bounded(start, 1e6) || !bounded(end, 1e6) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid capsule".into());
        }
        let inverse = self.rotation.inverse();
        let a = inverse.rotate_vector(sub(start, self.position));
        let b = inverse.rotate_vector(sub(end, self.position));
        let (axis, witness) = segment_box_witness(
            a.map(f64::from),
            b.map(f64::from),
            self.half_extents.map(f64::from),
        );
        let delta: V = std::array::from_fn(|i| (axis[i] - witness[i]) as f32);
        let distance = dot(delta, delta).sqrt();
        if distance > radius {
            return Ok(None);
        }
        let (normal, point, penetration) = if distance > 1e-7 {
            (
                scale(delta, 1. / distance),
                witness.map(|x| x as f32),
                radius - distance,
            )
        } else {
            // The segment intersects the box. The box plus segment is a
            // zonotope whose face normals are box axes and edge cross products.
            let center = scale(add(a, b), 0.5);
            let segment = scale(sub(b, a), 0.5);
            let axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
            let mut depth = f32::INFINITY;
            let mut normal = [0.; 3];
            for raw in axes
                .into_iter()
                .chain(axes.map(|axis| cross(segment, axis)))
            {
                let Ok(n) = unit(raw) else { continue };
                let projection = dot(center, n);
                let extent: f32 = (0..3)
                    .map(|i| self.half_extents[i] * n[i].abs())
                    .sum::<f32>()
                    + dot(segment, n).abs();
                let candidate = (extent - projection.abs()).max(0.);
                if candidate < depth {
                    depth = candidate;
                    normal = scale(n, if projection < 0. { -1. } else { 1. });
                }
            }
            let point = std::array::from_fn(|i| {
                if normal[i].abs() > 1e-6 {
                    self.half_extents[i] * normal[i].signum()
                } else {
                    witness[i] as f32
                }
            });
            (normal, point, depth + radius)
        };
        Ok(Some(BoxCapsuleContact {
            point: add(self.position, self.rotation.rotate_vector(point)),
            normal: self.rotation.rotate_vector(normal),
            penetration,
        }))
    }

    /// Sweep a capsule with world-space segment endpoints and a fixed radius.
    /// The box translates with its velocity and keeps its orientation fixed.
    /// Initial penetration is excluded, as in the sphere sweep.
    pub fn sweep_capsule_translation(
        &self,
        start: V,
        end: V,
        velocity: V,
        radius: f32,
        duration: f32,
    ) -> Result<Option<BoxCapsuleSweepHit>, String> {
        if !bounded(start, 1e6)
            || !bounded(end, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid capsule sweep".into());
        }
        if duration == 0. {
            return Ok(None);
        }
        if start == end {
            return Ok(self
                .sweep_sphere_translation(start, velocity, radius, duration)?
                .map(|hit| BoxCapsuleSweepHit {
                    time: hit.time,
                    point: hit.point,
                    normal: hit.normal,
                }));
        }
        let inverse = self.rotation.inverse();
        let a = inverse
            .rotate_vector(sub(start, self.position))
            .map(f64::from);
        let b = inverse
            .rotate_vector(sub(end, self.position))
            .map(f64::from);
        let v = inverse
            .rotate_vector(sub(velocity, self.velocity))
            .map(f64::from);
        let half = self.half_extents.map(f64::from);
        let radius_sq = f64::from(radius).powi(2);
        // Reject disjoint swept bounds before the closest-point search.
        for i in 0..3 {
            let travel = v[i] * f64::from(duration);
            let low = a[i].min(b[i]) + travel.min(0.);
            let high = a[i].max(b[i]) + travel.max(0.);
            let extent = half[i] + f64::from(radius);
            if low > extent || high < -extent {
                return Ok(None);
            }
        }
        let sample = |t: f64| {
            let (segment, point) = segment_box_witness(
                std::array::from_fn(|i| a[i] + v[i] * t),
                std::array::from_fn(|i| b[i] + v[i] * t),
                half,
            );
            let delta: [f64; 3] = std::array::from_fn(|i| segment[i] - point[i]);
            let distance: f64 = delta.iter().map(|x| x * x).sum();
            let slope: f64 = (0..3).map(|i| delta[i] * v[i]).sum();
            (distance, slope, delta, point)
        };
        let initial = sample(0.);
        if initial.0 < radius_sq || initial.1 >= 0. {
            return Ok(None);
        }
        if initial.0 == radius_sq {
            let normal = self
                .rotation
                .rotate_vector(unit(initial.2.map(|x| x as f32))?);
            return Ok(Some(BoxCapsuleSweepHit {
                time: 0.,
                point: add(
                    self.position,
                    self.rotation.rotate_vector(initial.3.map(|x| x as f32)),
                ),
                normal,
            }));
        }
        // Squared distance between convex sets is convex under translation.
        // Find its minimum, then bisect the descending interval for first entry.
        let mut lo = 0.;
        let mut hi = f64::from(duration);
        if sample(hi).1 > 0. {
            for _ in 0..60 {
                let mid = (lo + hi) * 0.5;
                if sample(mid).1 < 0. {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
        }
        if sample(hi).0 > radius_sq {
            return Ok(None);
        }
        lo = 0.;
        for _ in 0..60 {
            let mid = (lo + hi) * 0.5;
            if sample(mid).0 > radius_sq {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (_, slope, delta, point) = sample(hi);
        if slope >= 0. {
            return Ok(None);
        }
        let normal = self.rotation.rotate_vector(unit(delta.map(|x| x as f32))?);
        let time = hi as f32;
        Ok(Some(BoxCapsuleSweepHit {
            time,
            point: add(
                add(self.position, scale(self.velocity, time)),
                self.rotation.rotate_vector(point.map(|x| x as f32)),
            ),
            normal,
        }))
    }

    /// Sweep a sphere against this translating box with orientation frozen.
    /// Initial penetration is excluded. Velocity is the sphere's world velocity.
    pub fn sweep_sphere_translation(
        &self,
        center: V,
        velocity: V,
        radius: f32,
        duration: f32,
    ) -> Result<Option<BoxSphereSweepHit>, String> {
        if !bounded(center, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid sphere sweep".into());
        }
        let inverse = self.rotation.inverse();
        let p = inverse
            .rotate_vector(sub(center, self.position))
            .map(f64::from);
        let v = inverse
            .rotate_vector(sub(velocity, self.velocity))
            .map(f64::from);
        let h = self.half_extents.map(f64::from);
        let radius = f64::from(radius);
        let distance_sq: f64 = (0..3)
            .map(|i| (p[i] - p[i].clamp(-h[i], h[i])).powi(2))
            .sum();
        if distance_sq < radius * radius {
            return Ok(None);
        }
        // Between slab crossings the squared distance to the box is quadratic.
        let end = f64::from(duration);
        let mut times = vec![0., end];
        for i in 0..3 {
            if v[i].abs() > 1e-12 {
                for face in [-h[i], h[i]] {
                    let t = (face - p[i]) / v[i];
                    if t > 0. && t < end {
                        times.push(t);
                    }
                }
            }
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        for interval in times.windows(2) {
            let (lo, hi) = (interval[0], interval[1]);
            let mid = (lo + hi) * 0.5;
            let (mut a, mut b, mut c) = (0., 0., -radius * radius);
            for i in 0..3 {
                let q = p[i] + v[i] * mid;
                let face = if q < -h[i] {
                    -h[i]
                } else if q > h[i] {
                    h[i]
                } else {
                    continue;
                };
                let offset = p[i] - face;
                a += v[i] * v[i];
                b += offset * v[i];
                c += offset * offset;
            }
            if a < 1e-20 {
                continue;
            }
            let discriminant = b * b - a * c;
            if discriminant < 0. {
                continue;
            }
            let root = discriminant.sqrt();
            let t = if b < 0. && -b + root > 0. {
                c / (-b + root)
            } else {
                (-b - root) / a
            };
            if t < lo - 1e-9 || t > hi + 1e-9 || t < -1e-9 || t > end + 1e-9 || b + a * t >= 0. {
                continue;
            }
            let t = t.clamp(0., end);
            let local: [f64; 3] = std::array::from_fn(|i| p[i] + v[i] * t);
            let nearest: [f64; 3] = std::array::from_fn(|i| local[i].clamp(-h[i], h[i]));
            let normal = self.rotation.rotate_vector(unit(std::array::from_fn(|i| {
                (local[i] - nearest[i]) as f32
            }))?);
            let nearest = nearest.map(|v| v as f32);
            let t = t as f32;
            let position = add(self.position, scale(self.velocity, t));
            return Ok(Some(BoxSphereSweepHit {
                time: t,
                point: add(position, self.rotation.rotate_vector(nearest)),
                normal,
            }));
        }
        Ok(None)
    }

    /// Test all face and edge separating axes. Touching boxes have zero penetration.
    pub fn overlap(&self, other: &Self) -> Option<BoxContact> {
        let a = self.axes();
        let b = other.axes();
        let delta = sub(self.position, other.position);
        let mut best = BoxContact {
            normal: [0.; 3],
            penetration: f32::INFINITY,
        };
        for raw in a
            .into_iter()
            .chain(b)
            .chain(a.into_iter().flat_map(|x| b.map(|y| cross(x, y))))
        {
            let length = dot(raw, raw).sqrt();
            if length < 1e-6 {
                continue;
            }
            let axis = scale(raw, 1. / length);
            let separation = dot(delta, axis);
            let depth = self.radius_on(axis, a) + other.radius_on(axis, b) - separation.abs();
            if depth < -1e-6 {
                return None;
            }
            if depth < best.penetration {
                best = BoxContact {
                    normal: scale(axis, if separation < 0. { -1. } else { 1. }),
                    penetration: depth.max(0.),
                };
            }
        }
        Some(best)
    }

    /// Sweep both boxes using linear velocities and frozen orientations.
    /// Initial penetration is handled by overlap queries. Angular motion is
    /// excluded, so this is not rotational CCD.
    pub fn sweep_translation(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<BoxSweepHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid box sweep duration".into());
        }
        let a = self.axes();
        let b = other.axes();
        let delta = sub(self.position, other.position);
        let velocity = sub(self.velocity, other.velocity);
        let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut normal = [0.; 3];
        for raw in a
            .into_iter()
            .chain(b)
            .chain(a.into_iter().flat_map(|x| b.map(|y| cross(x, y))))
        {
            let length = dot(raw, raw).sqrt();
            if length < 1e-6 {
                continue;
            }
            let axis = scale(raw, 1. / length);
            let offset = dot(delta, axis);
            let speed = dot(velocity, axis);
            let radius = self.radius_on(axis, a) + other.radius_on(axis, b);
            if speed.abs() < 1e-8 {
                // Sliding along a touching face cannot create a new impact.
                if offset.abs() >= radius {
                    return Ok(None);
                }
                continue;
            }
            let t0 = (-radius - offset) / speed;
            let t1 = (radius - offset) / speed;
            let near = t0.min(t1);
            if near > enter {
                enter = near;
                normal = scale(axis, -speed.signum());
            }
            exit = exit.min(t0.max(t1));
            if enter >= exit {
                return Ok(None);
            }
        }
        if enter < 0. || enter > duration || exit <= 0. {
            return Ok(None);
        }
        Ok(Some(BoxSweepHit {
            time: enter,
            normal,
        }))
    }

    fn separating_gap(&self, other: &Self) -> (f32, V) {
        let a = self.axes();
        let b = other.axes();
        let delta = sub(self.position, other.position);
        let (mut gap, mut normal) = (f32::NEG_INFINITY, [0.; 3]);
        for raw in a
            .into_iter()
            .chain(b)
            .chain(a.into_iter().flat_map(|x| b.map(|y| cross(x, y))))
        {
            let length = dot(raw, raw).sqrt();
            if length < 1e-6 {
                continue;
            }
            let axis = scale(raw, 1. / length);
            let offset = dot(delta, axis);
            let separation = offset.abs() - self.radius_on(axis, a) - other.radius_on(axis, b);
            if separation > gap {
                gap = separation;
                normal = scale(axis, if offset < 0. { -1. } else { 1. });
            }
        }
        (gap, normal)
    }

    // A sphere encloses the box at every orientation. Test the closest
    // approach of the two linearly moving centers before running SAT sweeps.
    fn may_touch_during_motion(&self, other: &Self, duration: f32) -> bool {
        let delta: [f64; 3] =
            std::array::from_fn(|i| f64::from(self.position[i]) - f64::from(other.position[i]));
        let velocity: [f64; 3] =
            std::array::from_fn(|i| f64::from(self.velocity[i]) - f64::from(other.velocity[i]));
        let speed2: f64 = velocity.iter().map(|v| v * v).sum();
        let time = if speed2 > 0. {
            let dot: f64 = (0..3).map(|i| delta[i] * velocity[i]).sum();
            (-dot / speed2).clamp(0., f64::from(duration))
        } else {
            0.
        };
        let distance2: f64 = (0..3)
            .map(|i| (delta[i] + velocity[i] * time).powi(2))
            .sum();
        let radius = |b: &Self| {
            b.half_extents
                .iter()
                .map(|&v| f64::from(v).powi(2))
                .sum::<f64>()
                .sqrt()
        };
        // Account for contact tolerance and rounding in the f32 pose updates.
        let scale = self
            .position
            .iter()
            .chain(other.position.iter())
            .chain(self.velocity.iter())
            .chain(other.velocity.iter())
            .map(|v| f64::from(v.abs()))
            .sum::<f64>();
        let reach =
            radius(self) + radius(other) + 1e-4 + 8. * f64::from(f32::EPSILON) * (scale + 1.);
        distance2 <= reach * reach
    }

    /// Conservative advancement with constant world angular velocities.
    /// This predicts kinematic motion, not torque-free rigid-body integration.
    /// Returns an error if the iteration budget cannot resolve a near-grazing case.
    pub fn sweep_kinematic(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<BoxMotionHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid kinematic sweep duration".into());
        }
        if !self.may_touch_during_motion(other, duration) {
            return Ok(None);
        }
        self.sweep_with_angular_velocities(
            other,
            duration,
            self.angular_velocity(),
            other.angular_velocity(),
        )
    }

    fn sweep_with_angular_velocities(
        &self,
        other: &Self,
        duration: f32,
        wa: V,
        wb: V,
    ) -> Result<Option<BoxMotionHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid kinematic sweep duration".into());
        }
        let length = |v: V| dot(v, v).sqrt();
        let speed_bound = length(sub(self.velocity, other.velocity))
            + length(wa) * length(self.half_extents)
            + length(wb) * length(other.half_extents);
        if !speed_bound.is_finite() {
            return Err("Invalid kinematic speed".into());
        }
        let mut time = 0.;
        for _ in 0..128 {
            let mut a = self.clone();
            let mut b = other.clone();
            a.position = add(a.position, scale(a.velocity, time));
            b.position = add(b.position, scale(b.velocity, time));
            a.rotation = a.rotation.advance_world(wa, time)?;
            b.rotation = b.rotation.advance_world(wb, time)?;
            let (gap, normal) = a.separating_gap(&b);
            if gap <= 1e-4 {
                return Ok(Some(BoxMotionHit {
                    time,
                    normal,
                    initial_overlap: time == 0. && gap < 0.,
                }));
            }
            if speed_bound == 0. {
                return Ok(None);
            }
            let next = time + gap / speed_bound;
            if next > duration {
                return Ok(None);
            }
            if next <= time {
                return Err("Kinematic sweep precision exhausted".into());
            }
            time = next;
        }
        Err("Kinematic sweep iteration budget exhausted".into())
    }

    fn angular_speed_bound(&self) -> f32 {
        let min_inertia = self.inertia().into_iter().fold(f32::INFINITY, f32::min);
        dot(self.angular_momentum, self.angular_momentum).sqrt() / min_inertia
    }

    fn midpoint_angular_velocity(&self, dt: f32) -> Result<V, String> {
        let omega = self.angular_velocity();
        if !bounded(omega, 1000.) {
            return Err("Rigid box motion exceeds limits".into());
        }
        let mid = self.rotation.advance_world(omega, dt * 0.5)?;
        let omega = self.inertia_world(self.angular_momentum, true, mid);
        if !bounded(omega, 1000.) {
            return Err("Rigid box motion exceeds limits".into());
        }
        Ok(omega)
    }

    /// Sweep along a bounded, piecewise midpoint approximation of torque-free
    /// motion. Each segment uses the same orientation update as `advance`.
    /// A hit is a tolerance-based estimate along that numerical trajectory.
    pub fn sweep_free_motion(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<BoxMotionHit>, String> {
        Ok(self
            .free_motion_poses(other, duration)?
            .map(|(hit, _, _)| hit))
    }

    /// Return a representative contact point on the same numerical trajectory
    /// used by `sweep_free_motion`. Initial overlaps use the manifold centroid.
    pub fn sweep_free_motion_contact(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<BoxMotionContact>, String> {
        let Some((hit, a, b)) = self.free_motion_poses(other, duration)? else {
            return Ok(None);
        };
        let centroid = |manifold: BoxManifold| {
            scale(
                manifold.points.iter().copied().fold([0.; 3], add),
                1. / manifold.points.len() as f32,
            )
        };
        let point = if let Some(manifold) = a.manifold(&b) {
            centroid(manifold)
        } else {
            // The sweep stops slightly before contact. Probe a small distance
            // inward to obtain a face patch when possible, then undo half the
            // probe displacement on its representative point.
            let shift = scale(hit.normal, 0.0005);
            let mut probe = a.clone();
            probe.position = sub(probe.position, shift);
            if let Some(manifold) = probe.manifold(&b) {
                add(centroid(manifold), scale(shift, 0.5))
            } else {
                let witness = a
                    .closest_box_points(&b)
                    .ok_or("Missing contact witnesses")?;
                scale(add(witness.on_self, witness.on_other), 0.5)
            }
        };
        Ok(Some(BoxMotionContact { hit, point }))
    }

    fn free_motion_poses(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<(BoxMotionHit, Self, Self)>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid free-motion sweep duration".into());
        }
        if !self.may_touch_during_motion(other, duration) {
            return Ok(None);
        }
        // The largest inverse principal inertia bounds angular speed for any pose.
        let speed = self.angular_speed_bound().max(other.angular_speed_bound());
        if !speed.is_finite() {
            return Err("Invalid free-motion angular speed".into());
        }
        let segments = (duration * speed / 0.05).ceil().max(1.) as usize;
        if segments > 1024 {
            return Err("Free-motion sweep segment budget exhausted".into());
        }
        let dt = duration / segments as f32;
        let (mut a, mut b) = (self.clone(), other.clone());
        for segment in 0..segments {
            let wa = a.midpoint_angular_velocity(dt)?;
            let wb = b.midpoint_angular_velocity(dt)?;
            if let Some(mut hit) = a.sweep_with_angular_velocities(&b, dt, wa, wb)? {
                a.position = add(a.position, scale(a.velocity, hit.time));
                b.position = add(b.position, scale(b.velocity, hit.time));
                a.rotation = a.rotation.advance_world(wa, hit.time)?;
                b.rotation = b.rotation.advance_world(wb, hit.time)?;
                hit.time += segment as f32 * dt;
                hit.initial_overlap &= segment == 0;
                return Ok(Some((hit, a, b)));
            }
            a.advance(dt)?;
            b.advance(dt)?;
        }
        Ok(None)
    }

    fn corners(&self) -> [V; 8] {
        std::array::from_fn(|bits| {
            let local = std::array::from_fn(|i| {
                if bits & (1 << i) == 0 {
                    -self.half_extents[i]
                } else {
                    self.half_extents[i]
                }
            });
            add(self.position, self.rotation.rotate_vector(local))
        })
    }

    // Clip a segment to the solid box, returning its endpoints in world space.
    fn clip_segment(&self, start: V, end: V) -> Option<(V, V)> {
        let inverse = self.rotation.inverse();
        let p = inverse.rotate_vector(sub(start, self.position));
        let d = inverse.rotate_vector(sub(end, start));
        let (mut enter, mut exit) = (0f32, 1f32);
        for i in 0..3 {
            if d[i].abs() < 1e-8 {
                if p[i].abs() > self.half_extents[i] + 1e-6 {
                    return None;
                }
            } else {
                let a = (-self.half_extents[i] - p[i]) / d[i];
                let b = (self.half_extents[i] - p[i]) / d[i];
                enter = enter.max(a.min(b));
                exit = exit.min(a.max(b));
                if enter > exit + 1e-6 {
                    return None;
                }
            }
        }
        let delta = sub(end, start);
        Some((
            add(start, scale(delta, enter.clamp(0., 1.))),
            add(start, scale(delta, exit.clamp(0., 1.))),
        ))
    }

    /// Build up to four points on the separating plane from the intersection
    /// polytope. Deep overlaps may require position correction by the caller.
    pub fn manifold(&self, other: &Self) -> Option<BoxManifold> {
        let contact = self.overlap(other)?;
        let n = contact.normal;
        let plane = (dot(self.position, n) - self.radius_on(n, self.axes())
            + dot(other.position, n)
            + other.radius_on(n, other.axes()))
            * 0.5;
        let mut points: Vec<V> = Vec::new();
        for (shape, clip) in [(self, other), (other, self)] {
            let corners = shape.corners();
            for i in 0..8 {
                for axis in 0..3 {
                    if i & (1 << axis) != 0 {
                        continue;
                    }
                    if let Some((a, b)) = clip.clip_segment(corners[i], corners[i | (1 << axis)]) {
                        for point in [a, b] {
                            let projected = add(point, scale(n, plane - dot(point, n)));
                            if !points
                                .iter()
                                .any(|&p| dot(sub(p, projected), sub(p, projected)) < 1e-8)
                            {
                                points.push(projected);
                            }
                        }
                    }
                }
            }
        }
        if points.is_empty() {
            // A tolerance-only touch may have no clipped intersection.
            let mid = scale(add(self.position, other.position), 0.5);
            points.push(add(mid, scale(n, plane - dot(mid, n))));
        }
        if points.len() > 4 {
            let center = scale(
                points.iter().copied().fold([0.; 3], add),
                1. / points.len() as f32,
            );
            let mut chosen: Vec<V> = Vec::with_capacity(4);
            for _ in 0..4 {
                let score = |p: V| {
                    if chosen.is_empty() {
                        dot(sub(p, center), sub(p, center))
                    } else if chosen.len() == 2 {
                        let area = cross(sub(chosen[1], chosen[0]), sub(p, chosen[0]));
                        dot(area, area)
                    } else {
                        chosen
                            .iter()
                            .map(|&q| dot(sub(p, q), sub(p, q)))
                            .fold(f32::INFINITY, f32::min)
                    }
                };
                let best = points
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| score(**a).total_cmp(&score(**b)))
                    .map(|(i, _)| i)
                    .unwrap();
                chosen.push(points.swap_remove(best));
            }
            points = chosen;
        }
        Some(BoxManifold { contact, points })
    }

    /// Cast a ray in world space. An origin inside the box returns distance zero.
    pub fn raycast(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
    ) -> Result<Option<BoxRayHit>, String> {
        if !bounded(origin, 1e6) || !(0. ..=1e6).contains(&max_distance) {
            return Err("Invalid box ray".into());
        }
        let direction = unit(direction)?;
        let inverse = self.rotation.inverse();
        let origin = inverse.rotate_vector(sub(origin, self.position));
        let local = inverse.rotate_vector(direction);
        let mut near: f32 = 0.;
        let mut far = max_distance;
        let mut normal = scale(direction, -1.);
        for i in 0..3 {
            if local[i].abs() < 1e-8 {
                if origin[i].abs() > self.half_extents[i] {
                    return Ok(None);
                }
                continue;
            }
            let a = (-self.half_extents[i] - origin[i]) / local[i];
            let b = (self.half_extents[i] - origin[i]) / local[i];
            if a.min(b) > near {
                near = a.min(b);
                let mut n = [0.; 3];
                n[i] = -local[i].signum();
                normal = self.rotation.rotate_vector(n);
            }
            far = far.min(a.max(b));
            if near > far {
                return Ok(None);
            }
        }
        Ok(Some(BoxRayHit {
            distance: near,
            normal,
        }))
    }

    /// Resolve a frictionless impulse at a caller-supplied contact point.
    /// Returns false when the bodies are already separating. No position correction is applied.
    pub fn resolve_contact(
        &mut self,
        other: &mut Self,
        point: V,
        normal: V,
        restitution: f32,
    ) -> Result<bool, String> {
        self.resolve_contact_with_friction(other, point, normal, restitution, 0.)
    }

    /// Resolve a single contact with Coulomb friction. The normal points toward self.
    pub fn resolve_contact_with_friction(
        &mut self,
        other: &mut Self,
        point: V,
        normal: V,
        restitution: f32,
        friction: f32,
    ) -> Result<bool, String> {
        if !bounded(point, 1e6)
            || !(0. ..=1.).contains(&restitution)
            || !(0. ..=2.).contains(&friction)
        {
            return Err("Invalid rigid contact".into());
        }
        let n = unit(normal)?;
        let ra = sub(point, self.position);
        let rb = sub(point, other.position);
        let va = add(self.velocity, cross(self.angular_velocity(), ra));
        let vb = add(other.velocity, cross(other.angular_velocity(), rb));
        let inward = dot(sub(va, vb), n);
        if inward >= 0. {
            return Ok(false);
        }
        let ca = cross(ra, n);
        let cb = cross(rb, n);
        let effective = 1. / self.mass
            + 1. / other.mass
            + dot(ca, self.inertia_world(ca, true, self.rotation))
            + dot(cb, other.inertia_world(cb, true, other.rotation));
        let impulse = scale(n, -(1. + restitution) * inward / effective);
        let mut a = self.clone();
        let mut b = other.clone();
        a.apply_impulse_at(point, impulse)?;
        b.apply_impulse_at(point, scale(impulse, -1.))?;
        let relative = sub(
            add(a.velocity, cross(a.angular_velocity(), ra)),
            add(b.velocity, cross(b.angular_velocity(), rb)),
        );
        let tangent = sub(relative, scale(n, dot(relative, n)));
        let speed = dot(tangent, tangent).sqrt();
        if friction > 0. && speed > 1e-6 {
            let t = scale(tangent, 1. / speed);
            let ta = cross(ra, t);
            let tb = cross(rb, t);
            let effective_t = 1. / a.mass
                + 1. / b.mass
                + dot(ta, a.inertia_world(ta, true, a.rotation))
                + dot(tb, b.inertia_world(tb, true, b.rotation));
            let magnitude = (speed / effective_t).min(friction * dot(impulse, n));
            let friction_impulse = scale(t, -magnitude);
            a.apply_impulse_at(point, friction_impulse)?;
            b.apply_impulse_at(point, scale(friction_impulse, -1.))?;
        }
        *self = a;
        *other = b;
        Ok(true)
    }

    /// Resolve a contact against an immovable surface with Coulomb friction.
    /// The normal points from the surface toward this box.
    pub fn resolve_static_contact(
        &mut self,
        point: V,
        normal: V,
        restitution: f32,
        friction: f32,
    ) -> Result<bool, String> {
        if !bounded(point, 1e6)
            || !(0. ..=1.).contains(&restitution)
            || !(0. ..=2.).contains(&friction)
        {
            return Err("Invalid static contact".into());
        }
        let n = unit(normal)?;
        let r = sub(point, self.position);
        let contact_velocity = |body: &Self| add(body.velocity, cross(body.angular_velocity(), r));
        let effective_mass = |body: &Self, axis: V| {
            let angular = cross(r, axis);
            1. / body.mass + dot(angular, body.inertia_world(angular, true, body.rotation))
        };
        let inward = dot(contact_velocity(self), n);
        if inward >= 0. {
            return Ok(false);
        }
        let normal_impulse = -(1. + restitution) * inward / effective_mass(self, n);
        let mut next = self.clone();
        next.apply_impulse_at(point, scale(n, normal_impulse))?;
        let v = contact_velocity(&next);
        let tangent = sub(v, scale(n, dot(v, n)));
        let speed = dot(tangent, tangent).sqrt();
        if speed > 1e-6 {
            let t = scale(tangent, 1. / speed);
            let impulse = (speed / effective_mass(&next, t)).min(friction * normal_impulse);
            next.apply_impulse_at(point, scale(t, -impulse))?;
        }
        *self = next;
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidBoxMaterial {
    pub restitution: f32,
    pub friction: f32,
}

impl Default for RigidBoxMaterial {
    fn default() -> Self {
        Self {
            restitution: 0.,
            friction: 0.5,
        }
    }
}

impl RigidBoxMaterial {
    pub fn validate(self) -> Result<(), String> {
        if !(0. ..=1.).contains(&self.restitution) || !(0. ..=2.).contains(&self.friction) {
            return Err("Invalid rigid contact material".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct WorldBody {
    id: u64,
    body: RigidBox,
    material: RigidBoxMaterial,
    fixed: bool,
    filter: RigidCollisionFilter,
    force: V,
    torque: V,
}

/// Static collision snapshots used by the experimental rigid-box solver.
/// Terrain and mesh instances should represent distinct objects.
#[derive(Clone, Copy, Default)]
pub struct RigidStaticSurfaces<'a> {
    pub terrain: Option<&'a crate::TerrainCollision>,
    pub meshes: Option<&'a crate::MeshCollision>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SurfaceKind {
    Terrain,
    Mesh,
}

impl RigidStaticSurfaces<'_> {
    fn contacts(
        self,
        body: &RigidBox,
        exclude: u64,
        stats: &mut RigidStepStats,
        refresh: bool,
    ) -> Result<Vec<(SurfaceKind, crate::RigidSurfaceContact)>, String> {
        let mut contacts = Vec::new();
        if let Some(terrain) = self.terrain {
            stats.terrain_contact_queries += 1;
            stats.terrain_contact_refreshes += usize::from(refresh);
            contacts.extend(
                terrain
                    .rigid_box_contacts(body, Some(exclude))?
                    .into_iter()
                    .map(|contact| (SurfaceKind::Terrain, contact)),
            );
        }
        if let Some(meshes) = self.meshes {
            stats.mesh_contact_queries += 1;
            stats.mesh_contact_refreshes += usize::from(refresh);
            let mesh_contacts = meshes.rigid_box_contacts(body, Some(exclude))?;
            contacts.extend(
                mesh_contacts
                    .into_iter()
                    .filter(|contact| {
                        !contacts
                            .iter()
                            .any(|(_, existing)| existing.object == contact.object)
                    })
                    .map(|contact| (SurfaceKind::Mesh, contact))
                    .collect::<Vec<_>>(),
            );
        }
        contacts.sort_by_key(|(_, contact)| contact.object);
        Ok(contacts)
    }

    fn sweep(
        self,
        body: &RigidBox,
        direction: V,
        max: f32,
        exclude: u64,
        stats: &mut RigidStepStats,
    ) -> Result<Option<(SurfaceKind, crate::RigidSurfaceSweepHit)>, String> {
        let mut best = None;
        if let Some(terrain) = self.terrain {
            stats.terrain_sweeps += 1;
            best = terrain
                .sweep_rigid_box(body, direction, max, Some(exclude))?
                .map(|hit| (SurfaceKind::Terrain, hit));
        }
        if let Some(meshes) = self.meshes {
            stats.mesh_sweeps += 1;
            if let Some(hit) = meshes.sweep_rigid_box(body, direction, max, Some(exclude))? {
                if best.is_none_or(|(_, old): (SurfaceKind, crate::RigidSurfaceSweepHit)| {
                    hit.distance < old.distance
                        || (hit.distance == old.distance && hit.object < old.object)
                }) {
                    best = Some((SurfaceKind::Mesh, hit));
                }
            }
        }
        Ok(best)
    }

    fn rotation_fallback(self, stats: &mut RigidStepStats) {
        stats.terrain_sweep_rotation_fallbacks += usize::from(self.terrain.is_some());
        stats.mesh_sweep_rotation_fallbacks += usize::from(self.meshes.is_some());
    }

    fn budget_exhausted(self, stats: &mut RigidStepStats) {
        stats.terrain_sweep_budget_exhaustions += usize::from(self.terrain.is_some());
        stats.mesh_sweep_budget_exhaustions += usize::from(self.meshes.is_some());
    }
}

// Translational static-surface CCD for boxes with no angular momentum. After an
// impact introduces rotation, the remaining time uses the discrete path.
fn advance_with_surface_sweeps(
    entry: &mut WorldBody,
    dt: f32,
    surfaces: RigidStaticSurfaces<'_>,
    material: RigidBoxMaterial,
    stats: &mut RigidStepStats,
) -> Result<(), String> {
    let mut remaining = dt;
    for _ in 0..4 {
        let velocity = entry.body.velocity;
        let speed = dot(velocity, velocity).sqrt();
        if remaining <= 1e-8
            || speed < 1e-8
            || entry.body.angular_momentum != [0.; 3]
            || !entry.filter.allows(RigidCollisionFilter::default())
        {
            if remaining > 1e-8
                && speed >= 1e-8
                && entry.body.angular_momentum != [0.; 3]
                && entry.filter.allows(RigidCollisionFilter::default())
            {
                surfaces.rotation_fallback(stats);
            }
            entry.body.advance(remaining)?;
            return Ok(());
        }
        let Some((kind, hit)) =
            surfaces.sweep(&entry.body, velocity, speed * remaining, entry.id, stats)?
        else {
            entry.body.advance(remaining)?;
            return Ok(());
        };
        match kind {
            SurfaceKind::Terrain => stats.terrain_sweep_hits += 1,
            SurfaceKind::Mesh => stats.mesh_sweep_hits += 1,
        }
        let elapsed = (hit.distance / speed).clamp(0., remaining);
        entry.body.advance(elapsed)?;
        remaining -= elapsed;
        let resolved = entry.body.resolve_static_contact(
            hit.point,
            hit.normal,
            entry.material.restitution.min(material.restitution),
            entry.material.friction.min(material.friction),
        )?;
        if !resolved {
            // Avoid repeatedly selecting the same zero-distance contact.
            entry.body.advance(remaining)?;
            return Ok(());
        }
    }
    // Stop at the last contact if the sweep iteration budget is exhausted.
    if remaining > 1e-8 {
        surfaces.budget_exhausted(stats);
    }
    Ok(())
}

/// Experimental discrete rigid-box world. It is not yet a scene physics backend.
#[derive(Clone, Debug)]
pub struct RigidBoxWorld {
    bodies: Vec<WorldBody>,
    gravity: V,
    distance_limits: BTreeMap<(u64, u64), crate::DistanceLimitJoint>,
    distance_limit_iterations: usize,
}

impl Default for RigidBoxWorld {
    fn default() -> Self {
        Self {
            bodies: Vec::new(),
            gravity: [0., -9.81, 0.],
            distance_limits: BTreeMap::new(),
            distance_limit_iterations: 4,
        }
    }
}

impl RigidBoxWorld {
    /// Exact-bit diagnostic fingerprint for same-build replay comparisons.
    /// This is not a cryptographic hash or a cross-platform determinism guarantee.
    pub fn state_fingerprint(&self) -> u64 {
        fn bytes(hash: &mut u64, data: &[u8]) {
            for &byte in data {
                *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
            }
        }
        fn floats(hash: &mut u64, values: impl IntoIterator<Item = f32>) {
            for value in values {
                bytes(hash, &value.to_bits().to_le_bytes());
            }
        }
        let mut hash = 0xcbf29ce484222325;
        bytes(&mut hash, b"gana-rigid-box-v1");
        floats(&mut hash, self.gravity);
        bytes(&mut hash, &(self.bodies.len() as u64).to_le_bytes());
        for entry in &self.bodies {
            bytes(&mut hash, &entry.id.to_le_bytes());
            bytes(&mut hash, &[u8::from(entry.fixed)]);
            bytes(&mut hash, &entry.filter.membership.to_le_bytes());
            bytes(&mut hash, &entry.filter.mask.to_le_bytes());
            floats(&mut hash, entry.force);
            floats(&mut hash, entry.torque);
            let body = &entry.body;
            floats(&mut hash, body.position);
            floats(&mut hash, body.velocity);
            floats(&mut hash, body.rotation.xyzw());
            floats(&mut hash, body.angular_momentum);
            floats(&mut hash, body.half_extents);
            floats(
                &mut hash,
                [
                    body.mass,
                    entry.material.restitution,
                    entry.material.friction,
                ],
            );
        }
        if !self.distance_limits.is_empty() {
            bytes(&mut hash, b"rigid-distance-limits-v1");
            bytes(
                &mut hash,
                &(self.distance_limit_iterations as u64).to_le_bytes(),
            );
            for joint in self.distance_limits.values() {
                bytes(&mut hash, &joint.a.to_le_bytes());
                bytes(&mut hash, &joint.b.to_le_bytes());
                floats(&mut hash, [joint.min_distance, joint.max_distance]);
            }
        }
        hash
    }

    pub fn set_gravity(&mut self, gravity: V) -> Result<(), String> {
        if !bounded(gravity, 1000.) {
            return Err("Invalid rigid world gravity".into());
        }
        self.gravity = gravity;
        Ok(())
    }

    /// Subtract a world-space origin delta from all body positions atomically.
    /// Velocities, forces and torques are vectors and remain unchanged. Callers
    /// must shift other world-space systems separately.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        if !bounded(delta, 1e6)
            || self
                .bodies
                .iter()
                .any(|entry| !bounded(sub(entry.body.position, delta), 1e6))
        {
            return Err("Invalid rigid world origin shift".into());
        }
        for entry in &mut self.bodies {
            entry.body.position = sub(entry.body.position, delta);
        }
        Ok(())
    }

    /// Insert a box under a unique nonzero ID. Fixed boxes must be at rest.
    pub fn insert(
        &mut self,
        id: u64,
        body: RigidBox,
        fixed: bool,
        material: RigidBoxMaterial,
    ) -> Result<(), String> {
        if id == 0
            || self.bodies.len() >= 256
            || !(0. ..=1.).contains(&material.restitution)
            || !(0. ..=2.).contains(&material.friction)
            || (fixed && (body.velocity != [0.; 3] || body.angular_momentum != [0.; 3]))
        {
            return Err("Invalid rigid world body".into());
        }
        match self.bodies.binary_search_by_key(&id, |b| b.id) {
            Ok(_) => Err("Duplicate rigid world body".into()),
            Err(index) => {
                self.bodies.insert(
                    index,
                    WorldBody {
                        id,
                        body,
                        fixed,
                        material,
                        filter: RigidCollisionFilter::default(),
                        force: [0.; 3],
                        torque: [0.; 3],
                    },
                );
                Ok(())
            }
        }
    }

    pub fn body(&self, id: u64) -> Option<&RigidBox> {
        self.bodies
            .binary_search_by_key(&id, |b| b.id)
            .ok()
            .map(|i| &self.bodies[i].body)
    }

    /// Constrain body centers to a distance interval. One body may be fixed.
    pub fn add_distance_limit(
        &mut self,
        mut joint: crate::DistanceLimitJoint,
    ) -> Result<(), String> {
        let fixed = |id| {
            self.bodies
                .binary_search_by_key(&id, |b| b.id)
                .ok()
                .map(|i| self.bodies[i].fixed)
        };
        let (Some(a_fixed), Some(b_fixed)) = (fixed(joint.a), fixed(joint.b)) else {
            return Err("Invalid rigid distance limit".into());
        };
        if joint.a == joint.b
            || (a_fixed && b_fixed)
            || !(0.001..=1e6).contains(&joint.min_distance)
            || !(joint.min_distance..=1e6).contains(&joint.max_distance)
            || self.distance_limits.len() >= 1024
        {
            return Err("Invalid rigid distance limit".into());
        }
        if joint.a > joint.b {
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        let key = (joint.a, joint.b);
        if self.distance_limits.contains_key(&key) {
            return Err("Duplicate rigid distance limit".into());
        }
        self.distance_limits.insert(key, joint);
        Ok(())
    }

    pub fn remove_distance_limit(&mut self, a: u64, b: u64) -> Option<crate::DistanceLimitJoint> {
        self.distance_limits.remove(&(a.min(b), a.max(b)))
    }

    /// Set the number of center-limit projection passes per substep.
    pub fn set_distance_limit_iterations(&mut self, iterations: usize) -> Result<(), String> {
        if !(1..=32).contains(&iterations) {
            return Err("Invalid rigid distance limit iterations".into());
        }
        self.distance_limit_iterations = iterations;
        Ok(())
    }

    pub fn distance_limit_iterations(&self) -> usize {
        self.distance_limit_iterations
    }

    pub fn distance_limit_diagnostics(&self) -> Vec<crate::DistanceLimitDiagnostic> {
        self.distance_limits
            .values()
            .map(|&joint| {
                let a = self.body(joint.a).unwrap();
                let b = self.body(joint.b).unwrap();
                let delta = sub(a.position, b.position);
                let distance = dot(delta, delta).sqrt();
                crate::DistanceLimitDiagnostic {
                    joint,
                    current_distance: distance,
                    error: distance - distance.clamp(joint.min_distance, joint.max_distance),
                    axial_speed: (distance > 1e-6)
                        .then(|| dot(sub(a.velocity, b.velocity), delta) / distance),
                }
            })
            .collect()
    }

    /// Set pair filtering for fixed or dynamic bodies. Explicit spatial queries
    /// remain unfiltered and use their existing exclusion argument.
    pub fn set_collision_filter(
        &mut self,
        id: u64,
        filter: RigidCollisionFilter,
    ) -> Result<(), String> {
        let index = self
            .bodies
            .binary_search_by_key(&id, |b| b.id)
            .map_err(|_| "Missing rigid world body")?;
        self.bodies[index].filter = filter;
        Ok(())
    }

    /// Sum kinetic energy of dynamic bodies only.
    pub fn kinetic_energy(&self) -> RigidKineticEnergy {
        self.bodies
            .iter()
            .filter(|body| !body.fixed)
            .map(|body| body.body.kinetic_energy())
            .fold(RigidKineticEnergy::default(), |sum, energy| {
                RigidKineticEnergy {
                    linear: sum.linear + energy.linear,
                    angular: sum.angular + energy.angular,
                }
            })
    }

    /// Dynamic body with the largest total kinetic energy. Ties use the
    /// lowest body ID, matching the world's deterministic body ordering.
    pub fn highest_kinetic_energy_body(&self) -> Option<(u64, RigidKineticEnergy)> {
        let mut highest: Option<(u64, RigidKineticEnergy)> = None;
        for body in self.bodies.iter().filter(|body| !body.fixed) {
            let energy = body.body.kinetic_energy();
            if highest
                .is_none_or(|(_, old)| energy.linear + energy.angular > old.linear + old.angular)
            {
                highest = Some((body.id, energy));
            }
        }
        highest
    }

    /// Snapshot current overlapping contact patches in body-ID order.
    /// Fixed/fixed pairs are omitted, as in the solver.
    pub fn contacts(&self) -> Vec<WorldRigidBoxContact> {
        self.candidates()
            .into_iter()
            .filter_map(|(a, b)| {
                let first = &self.bodies[a];
                let second = &self.bodies[b];
                first
                    .body
                    .manifold(&second.body)
                    .map(|manifold| WorldRigidBoxContact {
                        first: first.id,
                        second: second.id,
                        manifold,
                    })
            })
            .collect()
    }

    /// Inspect current contact geometry without stepping or changing the world.
    /// The limit bounds returned patches. Query work still depends on scene size.
    /// Normals point from `second` toward `first`.
    pub fn debug_snapshot(
        &self,
        surfaces: RigidStaticSurfaces<'_>,
        limit: usize,
    ) -> Result<RigidDebugSnapshot, String> {
        if !(1..=65_536).contains(&limit) {
            return Err("Invalid rigid debug contact limit".into());
        }
        let mut retained = std::collections::BTreeMap::new();
        let mut total_contacts = 0;
        let mut record = |contact: RigidDebugContact| {
            total_contacts += 1;
            retained.insert((contact.first, contact.second, contact.source), contact);
            if retained.len() > limit {
                retained.pop_last();
            }
        };
        for contact in self.contacts() {
            record(RigidDebugContact {
                first: contact.first,
                second: contact.second,
                source: RigidDebugContactSource::Body,
                normal: contact.manifold.contact.normal,
                penetration: contact.manifold.contact.penetration,
                points: contact.manifold.points,
            });
        }
        let mut stats = RigidStepStats::default();
        for entry in &self.bodies {
            if entry.fixed || !entry.filter.allows(RigidCollisionFilter::default()) {
                continue;
            }
            for (kind, contact) in surfaces.contacts(&entry.body, entry.id, &mut stats, false)? {
                record(RigidDebugContact {
                    first: entry.id,
                    second: contact.object,
                    source: match kind {
                        SurfaceKind::Terrain => RigidDebugContactSource::Terrain,
                        SurfaceKind::Mesh => RigidDebugContactSource::Mesh,
                    },
                    normal: contact.normal,
                    penetration: contact.penetration,
                    points: contact.points,
                });
            }
        }
        Ok(RigidDebugSnapshot {
            contacts: retained.into_values().collect(),
            total_contacts,
            kinetic_energy: self.kinetic_energy(),
        })
    }

    /// Find the nearest box hit, optionally excluding one body. Equal-distance
    /// hits are resolved by the lowest body ID.
    pub fn raycast(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        exclude: Option<u64>,
    ) -> Result<Option<WorldBoxRayHit>, String> {
        self.raycast_with_mask(origin, direction, max_distance, exclude, None)
    }

    /// Query bodies whose membership intersects the mask. Pair collision masks
    /// do not affect spatial queries.
    pub fn raycast_filtered(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        exclude: Option<u64>,
        mask: u32,
    ) -> Result<Option<WorldBoxRayHit>, String> {
        self.raycast_with_mask(origin, direction, max_distance, exclude, Some(mask))
    }

    fn raycast_with_mask(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Option<WorldBoxRayHit>, String> {
        if !bounded(origin, 1e6) || !(0. ..=1e6).contains(&max_distance) {
            return Err("Invalid world ray".into());
        }
        let direction = unit(direction)?;
        let mut best: Option<WorldBoxRayHit> = None;
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = entry.body.raycast(origin, direction, max_distance)? {
                if best.is_none_or(|previous| hit.distance < previous.hit.distance) {
                    best = Some(WorldBoxRayHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Return all matching ray hits by distance, breaking ties by body ID.
    pub fn raycast_all(
        &self,
        origin: V,
        direction: V,
        max_distance: f32,
        exclude: Option<u64>,
        mask: u32,
    ) -> Result<Vec<WorldBoxRayHit>, String> {
        if !bounded(origin, 1e6) || !(0. ..=1e6).contains(&max_distance) {
            return Err("Invalid world ray".into());
        }
        let direction = unit(direction)?;
        let mut hits = Vec::new();
        for entry in &self.bodies {
            if Some(entry.id) == exclude || entry.filter.membership & mask == 0 {
                continue;
            }
            if let Some(hit) = entry.body.raycast(origin, direction, max_distance)? {
                hits.push(WorldBoxRayHit {
                    body: entry.id,
                    hit,
                });
            }
        }
        hits.sort_by(|a, b| {
            a.hit
                .distance
                .total_cmp(&b.hit.distance)
                .then(a.body.cmp(&b.body))
        });
        Ok(hits)
    }

    /// Query an oriented box against matching bodies in ascending ID order.
    /// Contact normals point from the body toward the query box.
    pub fn box_overlaps(
        &self,
        query: &RigidBox,
        exclude: Option<u64>,
        mask: u32,
    ) -> Vec<(u64, BoxContact)> {
        self.bodies
            .iter()
            .filter_map(|entry| {
                if Some(entry.id) == exclude || entry.filter.membership & mask == 0 {
                    return None;
                }
                query
                    .overlap(&entry.body)
                    .map(|contact| (entry.id, contact))
            })
            .collect()
    }

    /// Find the earliest constant-angular-velocity sweep against another box.
    pub fn sweep_kinematic(
        &self,
        id: u64,
        duration: f32,
    ) -> Result<Option<WorldBoxMotionHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid world kinematic sweep duration".into());
        }
        let body = self.body(id).ok_or("Missing rigid world body")?;
        let mut best: Option<WorldBoxMotionHit> = None;
        for entry in &self.bodies {
            if entry.id == id {
                continue;
            }
            if let Some(hit) = body.sweep_kinematic(&entry.body, duration)? {
                if best.is_none_or(|previous| hit.time < previous.hit.time) {
                    best = Some(WorldBoxMotionHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Find the earliest numerical free-motion hit, ordered by body ID on ties.
    pub fn sweep_free_motion(
        &self,
        id: u64,
        duration: f32,
    ) -> Result<Option<WorldBoxMotionHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid world free-motion sweep duration".into());
        }
        let body = self.body(id).ok_or("Missing rigid world body")?;
        let mut best: Option<WorldBoxMotionHit> = None;
        for entry in &self.bodies {
            if entry.id == id {
                continue;
            }
            if let Some(hit) = body.sweep_free_motion(&entry.body, duration)? {
                if best.is_none_or(|previous| hit.time < previous.hit.time) {
                    best = Some(WorldBoxMotionHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Return the earliest free-motion hit and its representative point.
    /// Equal-time results are ordered by body ID.
    pub fn sweep_free_motion_contact(
        &self,
        id: u64,
        duration: f32,
    ) -> Result<Option<WorldBoxMotionContact>, String> {
        let Some(hit) = self.sweep_free_motion(id, duration)? else {
            return Ok(None);
        };
        let body = self.body(id).ok_or("Missing rigid world body")?;
        let other = self.body(hit.body).ok_or("Missing rigid world body")?;
        let contact = body
            .sweep_free_motion_contact(other, duration)?
            .ok_or("Missing rigid world contact")?;
        Ok(Some(WorldBoxMotionContact {
            body: hit.body,
            contact,
        }))
    }

    /// Sweep a capsule against boxes, excluding initial penetrations.
    /// Equal-time hits use the lowest body ID.
    pub fn sweep_capsule_translation(
        &self,
        start: V,
        end: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
    ) -> Result<Option<WorldCapsuleSweepHit>, String> {
        self.sweep_capsule_with_mask(start, end, velocity, radius, duration, exclude, None)
    }

    /// Sweep against bodies whose membership intersects the query mask.
    #[allow(clippy::too_many_arguments)]
    pub fn sweep_capsule_filtered(
        &self,
        start: V,
        end: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: u32,
    ) -> Result<Option<WorldCapsuleSweepHit>, String> {
        self.sweep_capsule_with_mask(start, end, velocity, radius, duration, exclude, Some(mask))
    }

    /// Return all capsule hits ordered by time, then body ID.
    /// A missing mask includes all body memberships.
    #[allow(clippy::too_many_arguments)]
    pub fn sweep_capsule_all(
        &self,
        start: V,
        end: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Vec<WorldCapsuleSweepHit>, String> {
        if !bounded(start, 1e6)
            || !bounded(end, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid world capsule sweep".into());
        }
        let mut hits = Vec::new();
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = entry
                .body
                .sweep_capsule_translation(start, end, velocity, radius, duration)?
            {
                hits.push(WorldCapsuleSweepHit {
                    body: entry.id,
                    hit,
                });
            }
        }
        hits.sort_by(|a, b| a.hit.time.total_cmp(&b.hit.time).then(a.body.cmp(&b.body)));
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments)]
    fn sweep_capsule_with_mask(
        &self,
        start: V,
        end: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Option<WorldCapsuleSweepHit>, String> {
        if !bounded(start, 1e6)
            || !bounded(end, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid world capsule sweep".into());
        }
        let mut best: Option<WorldCapsuleSweepHit> = None;
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = entry
                .body
                .sweep_capsule_translation(start, end, velocity, radius, duration)?
            {
                if best.is_none_or(|previous| hit.time < previous.hit.time) {
                    best = Some(WorldCapsuleSweepHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Sweep a sphere against the boxes, ignoring initial penetrations.
    /// Equal-time hits are resolved by the lowest body ID.
    pub fn sweep_sphere_translation(
        &self,
        center: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
    ) -> Result<Option<WorldSphereSweepHit>, String> {
        self.sweep_sphere_with_mask(center, velocity, radius, duration, exclude, None)
    }

    /// Sweep against bodies whose membership intersects the query mask.
    pub fn sweep_sphere_filtered(
        &self,
        center: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: u32,
    ) -> Result<Option<WorldSphereSweepHit>, String> {
        self.sweep_sphere_with_mask(center, velocity, radius, duration, exclude, Some(mask))
    }

    /// Return all sphere hits ordered by time, then body ID.
    pub fn sweep_sphere_all(
        &self,
        center: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Vec<WorldSphereSweepHit>, String> {
        if !bounded(center, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid world sphere sweep".into());
        }
        let mut hits = Vec::new();
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = entry
                .body
                .sweep_sphere_translation(center, velocity, radius, duration)?
            {
                hits.push(WorldSphereSweepHit {
                    body: entry.id,
                    hit,
                });
            }
        }
        hits.sort_by(|a, b| a.hit.time.total_cmp(&b.hit.time).then(a.body.cmp(&b.body)));
        Ok(hits)
    }

    fn sweep_sphere_with_mask(
        &self,
        center: V,
        velocity: V,
        radius: f32,
        duration: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Option<WorldSphereSweepHit>, String> {
        if !bounded(center, 1e6)
            || !bounded(velocity, 1e4)
            || !(0.001..=1000.).contains(&radius)
            || !(0. ..=1.).contains(&duration)
        {
            return Err("Invalid world sphere sweep".into());
        }
        let mut best: Option<WorldSphereSweepHit> = None;
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = entry
                .body
                .sweep_sphere_translation(center, velocity, radius, duration)?
            {
                if best.is_none_or(|previous| hit.time < previous.hit.time) {
                    best = Some(WorldSphereSweepHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    /// Query capsule overlaps in ascending body ID order.
    pub fn capsule_contacts(
        &self,
        start: V,
        end: V,
        radius: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Vec<WorldCapsuleContact>, String> {
        if !bounded(start, 1e6) || !bounded(end, 1e6) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid world capsule".into());
        }
        let mut contacts = Vec::new();
        for entry in &self.bodies {
            if Some(entry.id) == exclude || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(contact) = entry.body.capsule_contact(start, end, radius)? {
                contacts.push(WorldCapsuleContact {
                    body: entry.id,
                    contact,
                });
            }
        }
        Ok(contacts)
    }

    /// Query solid boxes in ascending body ID order.
    pub fn sphere_contacts(
        &self,
        center: V,
        radius: f32,
        exclude: Option<u64>,
    ) -> Result<Vec<(u64, BoxSphereContact)>, String> {
        self.sphere_contacts_with_mask(center, radius, exclude, None)
    }

    /// Query sphere overlaps against bodies with matching membership.
    pub fn sphere_contacts_filtered(
        &self,
        center: V,
        radius: f32,
        exclude: Option<u64>,
        mask: u32,
    ) -> Result<Vec<(u64, BoxSphereContact)>, String> {
        self.sphere_contacts_with_mask(center, radius, exclude, Some(mask))
    }

    fn sphere_contacts_with_mask(
        &self,
        center: V,
        radius: f32,
        exclude: Option<u64>,
        mask: Option<u32>,
    ) -> Result<Vec<(u64, BoxSphereContact)>, String> {
        if !bounded(center, 1e6) || !(0.001..=1000.).contains(&radius) {
            return Err("Invalid world sphere".into());
        }
        let mut hits = Vec::new();
        for entry in &self.bodies {
            if Some(entry.id) != exclude && mask.is_none_or(|m| entry.filter.membership & m != 0) {
                if let Some(contact) = entry.body.sphere_contact(center, radius)? {
                    hits.push((entry.id, contact));
                }
            }
        }
        Ok(hits)
    }

    /// Find the earliest frozen-orientation linear sweep against another body.
    pub fn sweep_translation(
        &self,
        id: u64,
        duration: f32,
    ) -> Result<Option<WorldBoxSweepHit>, String> {
        self.sweep_translation_with_mask(id, duration, None)
    }

    /// Sweep a body against a query membership mask, independent of pair masks.
    pub fn sweep_translation_filtered(
        &self,
        id: u64,
        duration: f32,
        mask: u32,
    ) -> Result<Option<WorldBoxSweepHit>, String> {
        self.sweep_translation_with_mask(id, duration, Some(mask))
    }

    fn sweep_translation_with_mask(
        &self,
        id: u64,
        duration: f32,
        mask: Option<u32>,
    ) -> Result<Option<WorldBoxSweepHit>, String> {
        if !(0. ..=1.).contains(&duration) {
            return Err("Invalid world sweep duration".into());
        }
        let body = self.body(id).ok_or("Missing rigid world body")?;
        let mut best: Option<WorldBoxSweepHit> = None;
        for entry in &self.bodies {
            if entry.id == id || mask.is_some_and(|m| entry.filter.membership & m == 0) {
                continue;
            }
            if let Some(hit) = body.sweep_translation(&entry.body, duration)? {
                if best.is_none_or(|previous| hit.time < previous.hit.time) {
                    best = Some(WorldBoxSweepHit {
                        body: entry.id,
                        hit,
                    });
                }
            }
        }
        Ok(best)
    }

    pub fn remove(&mut self, id: u64) -> Option<RigidBox> {
        let index = self.bodies.binary_search_by_key(&id, |b| b.id).ok()?;
        self.distance_limits.retain(|&(a, b), _| a != id && b != id);
        Some(self.bodies.remove(index).body)
    }

    fn dynamic_entry_mut(&mut self, id: u64) -> Result<&mut WorldBody, String> {
        let index = self
            .bodies
            .binary_search_by_key(&id, |b| b.id)
            .map_err(|_| "Missing rigid world body")?;
        if self.bodies[index].fixed {
            return Err("Cannot modify a fixed body".into());
        }
        Ok(&mut self.bodies[index])
    }

    fn dynamic_body_mut(&mut self, id: u64) -> Result<&mut RigidBox, String> {
        Ok(&mut self.dynamic_entry_mut(id)?.body)
    }

    pub fn set_body_velocity(&mut self, id: u64, velocity: V) -> Result<(), String> {
        self.dynamic_body_mut(id)?.set_velocity(velocity)
    }

    pub fn set_body_angular_velocity(&mut self, id: u64, velocity: V) -> Result<(), String> {
        self.dynamic_body_mut(id)?.set_angular_velocity(velocity)
    }

    pub fn apply_body_angular_impulse(&mut self, id: u64, impulse: V) -> Result<(), String> {
        self.dynamic_body_mut(id)?.apply_angular_impulse(impulse)
    }

    /// Apply an impulse to a dynamic body without changing the world on failure.
    pub fn apply_impulse_at(&mut self, id: u64, point: V, impulse: V) -> Result<(), String> {
        self.dynamic_body_mut(id)?.apply_impulse_at(point, impulse)
    }

    /// Accumulate a world-space force at the center of mass for the next nonzero step.
    pub fn apply_force(&mut self, id: u64, force: V) -> Result<(), String> {
        let entry = self.dynamic_entry_mut(id)?;
        let total = add(entry.force, force);
        if !bounded(force, 1e10) || !bounded(total, 1e10) {
            return Err("Invalid rigid world force".into());
        }
        entry.force = total;
        Ok(())
    }

    /// Accumulate a world-space torque about the center of mass for the next step.
    pub fn apply_torque(&mut self, id: u64, torque: V) -> Result<(), String> {
        let entry = self.dynamic_entry_mut(id)?;
        let total = add(entry.torque, torque);
        if !bounded(torque, 1e16) || !bounded(total, 1e16) {
            return Err("Invalid rigid world torque".into());
        }
        entry.torque = total;
        Ok(())
    }

    /// Accumulate a world-space force and its torque about the current center.
    pub fn apply_force_at(&mut self, id: u64, point: V, force: V) -> Result<(), String> {
        let entry = self.dynamic_entry_mut(id)?;
        if !bounded(point, 1e6) || !bounded(force, 1e10) {
            return Err("Invalid rigid world force point".into());
        }
        let total_force = add(entry.force, force);
        let total_torque = add(entry.torque, cross(sub(point, entry.body.position), force));
        if !bounded(total_force, 1e10) || !bounded(total_torque, 1e16) {
            return Err("Rigid world force exceeds limits".into());
        }
        entry.force = total_force;
        entry.torque = total_torque;
        Ok(())
    }

    /// Discard the pending force and torque for a dynamic body.
    pub fn clear_forces(&mut self, id: u64) -> Result<(), String> {
        let entry = self.dynamic_entry_mut(id)?;
        entry.force = [0.; 3];
        entry.torque = [0.; 3];
        Ok(())
    }

    // Sweep world AABBs on X before performing the oriented narrow phase.
    fn candidates(&self) -> Vec<(usize, usize)> {
        let bounds: Vec<_> = self.bodies.iter().map(|b| b.body.bounds()).collect();
        let mut order: Vec<_> = (0..bounds.len()).collect();
        order.sort_unstable_by(|&a, &b| bounds[a].0[0].total_cmp(&bounds[b].0[0]).then(a.cmp(&b)));
        let mut pairs = Vec::new();
        for (offset, &a) in order.iter().enumerate() {
            for &b in &order[offset + 1..] {
                if bounds[b].0[0] > bounds[a].1[0] {
                    break;
                }
                if !(self.bodies[a].fixed && self.bodies[b].fixed)
                    && self.bodies[a].filter.allows(self.bodies[b].filter)
                    && (1..3).all(|i| {
                        bounds[a].0[i] <= bounds[b].1[i] && bounds[b].0[i] <= bounds[a].1[i]
                    })
                {
                    pairs.push((a.min(b), a.max(b)));
                }
            }
        }
        pairs.sort_unstable();
        pairs
    }

    fn substep(
        &mut self,
        dt: f32,
        stats: &mut RigidStepStats,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweep_surfaces: bool,
    ) -> Result<(), String> {
        stats.substeps += 1;
        for entry in &mut self.bodies {
            if !entry.fixed {
                let acceleration = add(self.gravity, scale(entry.force, 1. / entry.body.mass));
                entry
                    .body
                    .set_velocity(add(entry.body.velocity, scale(acceleration, dt)))?;
                entry.body.apply_angular_impulse(scale(entry.torque, dt))?;
                if let Some((surfaces, material)) = surfaces.filter(|_| sweep_surfaces) {
                    advance_with_surface_sweeps(entry, dt, surfaces, material, stats)?;
                } else {
                    entry.body.advance(dt)?;
                }
            }
        }
        let pairs = self.candidates();
        stats.candidate_pairs += pairs.len();
        let surface_contacts = if let Some((surfaces, _)) = surfaces {
            self.bodies
                .iter()
                .map(|entry| {
                    if entry.fixed || !entry.filter.allows(RigidCollisionFilter::default()) {
                        return Ok(Vec::new());
                    }
                    surfaces.contacts(&entry.body, entry.id, stats, false)
                })
                .collect::<Result<Vec<_>, String>>()?
        } else {
            Vec::new()
        };
        for _ in 0..4 {
            for &(i, j) in &pairs {
                let (left, right) = self.bodies.split_at_mut(j);
                let a = &mut left[i];
                let b = &mut right[0];
                let Some(manifold) = a.body.manifold(&b.body) else {
                    continue;
                };
                stats.manifold_solves += 1;
                stats.contact_point_solves += manifold.points.len();
                let restitution = a.material.restitution.min(b.material.restitution);
                let friction = a.material.friction.min(b.material.friction);
                for point in manifold.points {
                    if a.fixed {
                        b.body.resolve_static_contact(
                            point,
                            scale(manifold.contact.normal, -1.),
                            restitution,
                            friction,
                        )?;
                    } else if b.fixed {
                        a.body.resolve_static_contact(
                            point,
                            manifold.contact.normal,
                            restitution,
                            friction,
                        )?;
                    } else {
                        a.body.resolve_contact_with_friction(
                            &mut b.body,
                            point,
                            manifold.contact.normal,
                            restitution,
                            friction,
                        )?;
                    }
                }
            }
            if let Some((_, material)) = surfaces {
                for (entry, contacts) in self.bodies.iter_mut().zip(&surface_contacts) {
                    for (kind, contact) in contacts {
                        stats.manifold_solves += 1;
                        stats.contact_point_solves += contact.points.len();
                        match kind {
                            SurfaceKind::Terrain => {
                                stats.terrain_manifold_solves += 1;
                                stats.terrain_contact_point_solves += contact.points.len();
                            }
                            SurfaceKind::Mesh => {
                                stats.mesh_manifold_solves += 1;
                                stats.mesh_contact_point_solves += contact.points.len();
                            }
                        }
                        for &point in &contact.points {
                            entry.body.resolve_static_contact(
                                point,
                                contact.normal,
                                entry.material.restitution.min(material.restitution),
                                entry.material.friction.min(material.friction),
                            )?;
                        }
                    }
                }
            }
        }
        // Correct a fraction of the penetration after impulses, with a small slop.
        let mut moved_by_correction = vec![false; self.bodies.len()];
        // Limits act at the centers, so they do not add angular impulses.
        // Project before contact correction and refresh affected surface queries.
        for _ in 0..self.distance_limit_iterations {
            for joint in self.distance_limits.values() {
                let i = self
                    .bodies
                    .binary_search_by_key(&joint.a, |b| b.id)
                    .unwrap();
                let j = self
                    .bodies
                    .binary_search_by_key(&joint.b, |b| b.id)
                    .unwrap();
                let (left, right) = self.bodies.split_at_mut(j);
                let (a_entry, b_entry) = (&mut left[i], &mut right[0]);
                let (a, b) = (&mut a_entry.body, &mut b_entry.body);
                let delta = sub(a.position, b.position);
                let length = dot(delta, delta).sqrt();
                let normal = if length > 1e-6 {
                    scale(delta, 1. / length)
                } else {
                    [1., 0., 0.]
                };
                let ia = if a_entry.fixed { 0. } else { 1. / a.mass };
                let ib = if b_entry.fixed { 0. } else { 1. / b.mass };
                let correction =
                    (length - length.clamp(joint.min_distance, joint.max_distance)) / (ia + ib);
                let speed = dot(sub(a.velocity, b.velocity), normal);
                let impulse = if (length <= joint.min_distance && speed < 0.)
                    || (length >= joint.max_distance && speed > 0.)
                {
                    -speed / (ia + ib)
                } else {
                    0.
                };
                if correction != 0. || impulse != 0. {
                    stats.distance_limit_solves += 1;
                }
                if correction != 0. {
                    if !a_entry.fixed {
                        a.position = sub(a.position, scale(normal, correction * ia));
                    }
                    if !b_entry.fixed {
                        b.position = add(b.position, scale(normal, correction * ib));
                    }
                    if !bounded(a.position, 1e6) || !bounded(b.position, 1e6) {
                        return Err("Rigid distance correction exceeds limits".into());
                    }
                    moved_by_correction[i] |= !a_entry.fixed;
                    moved_by_correction[j] |= !b_entry.fixed;
                }
                if impulse != 0. {
                    if !a_entry.fixed {
                        a.set_velocity(add(a.velocity, scale(normal, impulse * ia)))?;
                    }
                    if !b_entry.fixed {
                        b.set_velocity(sub(b.velocity, scale(normal, impulse * ib)))?;
                    }
                }
            }
        }
        let correction_pairs = if moved_by_correction.iter().any(|&moved| moved) {
            self.candidates()
        } else {
            pairs
        };
        for (i, j) in correction_pairs {
            let (left, right) = self.bodies.split_at_mut(j);
            let a = &mut left[i];
            let b = &mut right[0];
            let Some(contact) = a.body.overlap(&b.body) else {
                continue;
            };
            let ia = if a.fixed { 0. } else { 1. / a.body.mass };
            let ib = if b.fixed { 0. } else { 1. / b.body.mass };
            let correction = 0.5 * (contact.penetration - 0.001).max(0.) / (ia + ib);
            if correction > 0. {
                moved_by_correction[i] |= ia > 0.;
                moved_by_correction[j] |= ib > 0.;
            }
            a.body.position = add(a.body.position, scale(contact.normal, correction * ia));
            b.body.position = sub(b.body.position, scale(contact.normal, correction * ib));
            if !bounded(a.body.position, 1e6) || !bounded(b.body.position, 1e6) {
                return Err("Rigid world correction exceeds limits".into());
            }
        }
        if let Some((surfaces, _)) = surfaces {
            for (index, entry) in self.bodies.iter_mut().enumerate() {
                if entry.fixed || !entry.filter.allows(RigidCollisionFilter::default()) {
                    continue;
                }
                // Impulses do not change poses. Reuse the initial surface query
                // unless a box-pair correction moved this body.
                let refreshed;
                let contacts = if moved_by_correction[index] {
                    refreshed = surfaces.contacts(&entry.body, entry.id, stats, true)?;
                    &refreshed
                } else {
                    &surface_contacts[index]
                };
                // Correct each surface plane, accounting for displacement already
                // applied by earlier contacts in this pass.
                let mut ordered: Vec<_> = contacts.iter().collect();
                ordered.sort_by(|a, b| {
                    b.1.penetration
                        .total_cmp(&a.1.penetration)
                        .then(a.1.object.cmp(&b.1.object))
                });
                let mut displacement = [0.; 3];
                for (_, contact) in ordered {
                    let depth = contact.penetration - dot(displacement, contact.normal);
                    let delta = scale(contact.normal, 0.5 * (depth - 0.001).max(0.));
                    entry.body.position = add(entry.body.position, delta);
                    displacement = add(displacement, delta);
                    if !bounded(entry.body.position, 1e6) {
                        return Err("Rigid surface correction exceeds limits".into());
                    }
                }
            }
        }
        Ok(())
    }

    /// Advance up to 0.1 seconds using bounded substeps. Discrete contacts can
    /// tunnel at high speed. On failure the original world is unchanged.
    pub fn step(&mut self, dt: f32) -> Result<(), String> {
        self.step_with_stats(dt).map(|_| ())
    }

    /// Advance atomically and return deterministic solver work counters.
    pub fn step_with_stats(&mut self, dt: f32) -> Result<RigidStepStats, String> {
        self.step_internal(dt, None, false)
    }

    /// Step against static heightfield triangles with a shared terrain material.
    /// Terrain uses the default collision group. Contacts are discrete.
    pub fn step_with_terrain(
        &mut self,
        dt: f32,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<RigidStepStats, String> {
        material.validate()?;
        self.step_with_static_surfaces(
            dt,
            RigidStaticSurfaces {
                terrain: Some(terrain),
                meshes: None,
            },
            material,
            false,
        )
    }

    /// Also sweep translating boxes against terrain. Rotation is not swept.
    /// Bodies with angular motion use the discrete contact path.
    pub fn step_with_terrain_sweeps(
        &mut self,
        dt: f32,
        terrain: &crate::TerrainCollision,
        material: RigidBoxMaterial,
    ) -> Result<RigidStepStats, String> {
        material.validate()?;
        self.step_with_static_surfaces(
            dt,
            RigidStaticSurfaces {
                terrain: Some(terrain),
                meshes: None,
            },
            material,
            true,
        )
    }

    /// Step against static terrain and mesh snapshots. Sweeps cover translation
    /// with fixed orientation. Rotating bodies use discrete contacts.
    pub fn step_with_static_surfaces(
        &mut self,
        dt: f32,
        surfaces: RigidStaticSurfaces<'_>,
        material: RigidBoxMaterial,
        sweeps: bool,
    ) -> Result<RigidStepStats, String> {
        material.validate()?;
        self.step_internal(dt, Some((surfaces, material)), sweeps)
    }

    fn step_internal(
        &mut self,
        dt: f32,
        surfaces: Option<(RigidStaticSurfaces<'_>, RigidBoxMaterial)>,
        sweep_surfaces: bool,
    ) -> Result<RigidStepStats, String> {
        if !(0. ..=0.1).contains(&dt) {
            return Err("Invalid rigid world timestep".into());
        }
        if dt == 0. {
            return Ok(RigidStepStats::default());
        }
        let steps = (dt * 120.).ceil().max(1.) as usize;
        let mut next = self.clone();
        let mut stats = RigidStepStats::default();
        for _ in 0..steps {
            next.substep(dt / steps as f32, &mut stats, surfaces, sweep_surfaces)?;
        }
        for entry in &mut next.bodies {
            entry.force = [0.; 3];
            entry.torque = [0.; 3];
        }
        *self = next;
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_distance_limits_project_centers_and_preserve_free_motion() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        for (id, x, mass, fixed) in [(1, 0., 1., false), (2, 4., 3., false), (3, 10., 1., true)] {
            let body = RigidBox::new([x, 0., 0.], [0.1; 3], mass, Rotation::default()).unwrap();
            world
                .insert(id, body, fixed, RigidBoxMaterial::default())
                .unwrap();
        }
        let joint = crate::DistanceLimitJoint {
            a: 2,
            b: 1,
            min_distance: 1.,
            max_distance: 2.,
        };
        assert!(world
            .add_distance_limit(crate::DistanceLimitJoint { b: 4, ..joint })
            .is_err());
        let before = world.state_fingerprint();
        world.add_distance_limit(joint).unwrap();
        assert_ne!(world.state_fingerprint(), before);
        assert!(world.add_distance_limit(joint).is_err());
        world.set_body_velocity(1, [-2., 0., 0.]).unwrap();
        let stats = world.step_with_stats(0.01).unwrap();
        assert!(stats.distance_limit_solves > 0);
        let diagnostic = world.distance_limit_diagnostics()[0];
        assert!(diagnostic.error.abs() < 1e-5);
        assert!(diagnostic.axial_speed.unwrap().abs() < 1e-5);
        world.set_body_velocity(1, [0.5, 0., 0.]).unwrap();
        world.step(0.01).unwrap();
        let diagnostic = world.distance_limit_diagnostics()[0];
        assert!(diagnostic.current_distance < 2.);
        assert!(diagnostic.current_distance > 1.);
        assert!(world.remove(2).is_some());
        assert!(world.distance_limit_diagnostics().is_empty());
    }

    #[test]
    fn rigid_distance_limits_separate_coincident_centers_without_rotation() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        for id in [1, 2] {
            let body = RigidBox::new([0.; 3], [0.1; 3], 1., Rotation::default()).unwrap();
            world
                .insert(id, body, false, RigidBoxMaterial::default())
                .unwrap();
        }
        world
            .add_distance_limit(crate::DistanceLimitJoint {
                a: 1,
                b: 2,
                min_distance: 1.,
                max_distance: 2.,
            })
            .unwrap();
        world.step(1. / 60.).unwrap();
        let limit = world.distance_limit_diagnostics()[0];
        assert!((limit.current_distance - 1.).abs() < 1e-5);
        for id in [1, 2] {
            assert_eq!(world.body(id).unwrap().angular_momentum(), [0.; 3]);
        }
    }

    #[test]
    fn rigid_distance_limit_passes_reduce_chain_error() {
        let error = |passes| {
            let mut world = RigidBoxWorld::default();
            world.set_gravity([0.; 3]).unwrap();
            assert_eq!(world.distance_limit_iterations(), 4);
            assert!(world.set_distance_limit_iterations(0).is_err());
            assert!(world.set_distance_limit_iterations(33).is_err());
            world.set_distance_limit_iterations(passes).unwrap();
            for id in 1..=8 {
                let body =
                    RigidBox::new([id as f32 * 2.2, 0., 0.], [0.1; 3], 1., Rotation::default())
                        .unwrap();
                world
                    .insert(id, body, false, RigidBoxMaterial::default())
                    .unwrap();
            }
            for id in 1..8 {
                world
                    .add_distance_limit(crate::DistanceLimitJoint {
                        a: id,
                        b: id + 1,
                        min_distance: 1.9,
                        max_distance: 2.1,
                    })
                    .unwrap();
            }
            world.step(1. / 120.).unwrap();
            world
                .distance_limit_diagnostics()
                .iter()
                .map(|d| d.error.abs())
                .sum::<f32>()
        };
        let low = error(1);
        let high = error(16);
        assert!(high < low * 0.1, "low={low}, high={high}");
    }

    #[test]
    #[ignore = "synthetic rigid limit cost benchmark, run in release with --ignored --nocapture"]
    fn benchmark_rigid_distance_limits() {
        for passes in [0, 4, 16] {
            let constrained = passes != 0;
            let mut world = RigidBoxWorld::default();
            world.set_gravity([0.; 3]).unwrap();
            if constrained {
                world.set_distance_limit_iterations(passes).unwrap();
            }
            for id in 1..=64 {
                let body =
                    RigidBox::new([id as f32 * 2.2, 0., 0.], [0.1; 3], 1., Rotation::default())
                        .unwrap();
                world
                    .insert(id, body, false, RigidBoxMaterial::default())
                    .unwrap();
            }
            if constrained {
                for id in 1..64 {
                    world
                        .add_distance_limit(crate::DistanceLimitJoint {
                            a: id,
                            b: id + 1,
                            min_distance: 1.9,
                            max_distance: 2.1,
                        })
                        .unwrap();
                }
            }
            let start = std::time::Instant::now();
            let mut stats = RigidStepStats::default();
            for _ in 0..120 {
                stats.accumulate(world.step_with_stats(1. / 60.).unwrap());
            }
            let elapsed = start.elapsed();
            let error = world
                .distance_limit_diagnostics()
                .iter()
                .map(|d| d.error.abs())
                .fold(0., f32::max);
            std::eprintln!("passes={passes} bodies=64 ticks=120 elapsed={elapsed:?} solves={} max_final_error={error}", stats.distance_limit_solves);
        }
    }

    #[test]
    fn filtered_sweeps_skip_nonmatching_nearer_bodies() {
        let mut world = RigidBoxWorld::default();
        for (id, x, membership) in [(1, -5., 1), (2, 0., 2), (3, 3., 4)] {
            let body = RigidBox::new([x, 0., 0.], [0.5; 3], 1., Rotation::default()).unwrap();
            world
                .insert(id, body, id != 1, RigidBoxMaterial::default())
                .unwrap();
            world
                .set_collision_filter(
                    id,
                    RigidCollisionFilter {
                        membership,
                        mask: 0,
                    },
                )
                .unwrap();
        }
        world.set_body_velocity(1, [10., 0., 0.]).unwrap();
        assert_eq!(world.sweep_translation(1, 1.).unwrap().unwrap().body, 2);
        assert_eq!(
            world
                .sweep_translation_filtered(1, 1., 4)
                .unwrap()
                .unwrap()
                .body,
            3
        );
        assert!(world
            .sweep_translation_filtered(1, 1., 0)
            .unwrap()
            .is_none());
        assert_eq!(
            world
                .sweep_sphere_filtered([-5., 0., 0.], [10., 0., 0.], 0.25, 1., Some(1), 4)
                .unwrap()
                .unwrap()
                .body,
            3
        );
        assert!(world
            .sweep_sphere_filtered([-5., 0., 0.], [f32::NAN, 0., 0.], 0.25, 1., None, 0)
            .is_err());
    }

    #[test]
    fn multi_hit_queries_order_and_filter_oriented_boxes() {
        let mut world = RigidBoxWorld::default();
        let rotation = Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap();
        for (id, x) in [(9, 4.), (4, 2.), (2, 2.)] {
            let body = RigidBox::new([x, 0., 0.], [1., 0.25, 0.5], 1., rotation).unwrap();
            world
                .insert(id, body, true, RigidBoxMaterial::default())
                .unwrap();
        }
        for id in [2, 4] {
            world
                .set_collision_filter(
                    id,
                    RigidCollisionFilter {
                        membership: 1,
                        mask: u32::MAX,
                    },
                )
                .unwrap();
        }
        world
            .set_collision_filter(
                9,
                RigidCollisionFilter {
                    membership: 2,
                    mask: 0,
                },
            )
            .unwrap();
        let hits = world
            .raycast_all([0.; 3], [1., 0., 0.], 10., None, u32::MAX)
            .unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.body).collect::<Vec<_>>(),
            vec![2, 4, 9]
        );
        let filtered = world
            .raycast_all([0.; 3], [1., 0., 0.], 10., Some(2), 2)
            .unwrap();
        assert_eq!(
            filtered.iter().map(|hit| hit.body).collect::<Vec<_>>(),
            vec![9]
        );
        assert!(world.raycast_all([0.; 3], [0.; 3], 10., None, 1).is_err());
        let query = RigidBox::new([2., 0.8, 0.], [0.1; 3], 1., Rotation::default()).unwrap();
        assert_eq!(
            world
                .box_overlaps(&query, Some(2), 1)
                .iter()
                .map(|h| h.0)
                .collect::<Vec<_>>(),
            vec![4]
        );
        let outside = RigidBox::new([2.8, 0., 0.], [0.1; 3], 1., Rotation::default()).unwrap();
        assert!(world.box_overlaps(&outside, None, u32::MAX).is_empty());
    }

    #[test]
    fn origin_shift_preserves_motion_and_pending_forces() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let body = RigidBox::new([120., 4., 0.], [1.; 3], 3., Rotation::default()).unwrap();
        world
            .insert(1, body, false, RigidBoxMaterial::default())
            .unwrap();
        world
            .apply_force_at(1, [120., 5., 0.], [6., 0., 0.])
            .unwrap();
        let mut shifted = world.clone();
        shifted.shift_origin([100., 0., 0.]).unwrap();
        world.step(0.05).unwrap();
        shifted.step(0.05).unwrap();
        let a = world.body(1).unwrap();
        let b = shifted.body(1).unwrap();
        close(sub(a.position(), [100., 0., 0.]), b.position(), 2e-4);
        close(a.velocity(), b.velocity(), 1e-6);
        close(a.angular_momentum(), b.angular_momentum(), 1e-6);
        let before = shifted.state_fingerprint();
        assert!(shifted.shift_origin([f32::NAN, 0., 0.]).is_err());
        assert!(shifted.shift_origin([-1e6, 0., 0.]).is_err());
        assert_eq!(shifted.state_fingerprint(), before);
    }

    #[test]
    fn collision_filters_require_both_masks_and_leave_queries_available() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let body = RigidBox::new([0.; 3], [1.; 3], 3., Rotation::default()).unwrap();
        world
            .insert(1, body.clone(), false, RigidBoxMaterial::default())
            .unwrap();
        world
            .insert(2, body, true, RigidBoxMaterial::default())
            .unwrap();
        let mut tracker = RigidContactTracker::default();
        assert_eq!(
            tracker.sample(&world),
            vec![RigidContactTransition::Began(1, 2)]
        );
        world
            .set_collision_filter(
                1,
                RigidCollisionFilter {
                    membership: 1,
                    mask: 2,
                },
            )
            .unwrap();
        world
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: 4,
                },
            )
            .unwrap();
        assert!(world.contacts().is_empty());
        assert_eq!(
            tracker.sample(&world),
            vec![RigidContactTransition::Ended(1, 2)]
        );
        assert_eq!(world.step_with_stats(0.001).unwrap().candidate_pairs, 0);
        assert_eq!(
            world
                .raycast([-3., 0., 0.], [1., 0., 0.], 10., None)
                .unwrap()
                .unwrap()
                .body,
            1
        );
        assert_eq!(
            world
                .raycast_filtered([-3., 0., 0.], [1., 0., 0.], 10., None, 2)
                .unwrap()
                .unwrap()
                .body,
            2
        );
        assert!(world
            .raycast_filtered([-3., 0., 0.], [1., 0., 0.], 10., None, 0)
            .unwrap()
            .is_none());
        let hits = world
            .sphere_contacts_filtered([0.; 3], 0.5, None, 2)
            .unwrap();
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), vec![2]);
        world
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: 1,
                },
            )
            .unwrap();
        assert_eq!(
            tracker.sample(&world),
            vec![RigidContactTransition::Began(1, 2)]
        );
        assert!(world
            .set_collision_filter(99, RigidCollisionFilter::default())
            .is_err());
    }

    #[test]
    fn step_stats_count_candidates_and_solver_work() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let body = RigidBox::new([0.; 3], [1.; 3], 3., Rotation::default()).unwrap();
        world
            .insert(1, body.clone(), false, RigidBoxMaterial::default())
            .unwrap();
        world
            .insert(2, body, true, RigidBoxMaterial::default())
            .unwrap();
        assert_eq!(
            world.step_with_stats(0.).unwrap(),
            RigidStepStats::default()
        );
        let stats = world.step_with_stats(0.001).unwrap();
        assert_eq!(stats.substeps, 1);
        assert_eq!(stats.candidate_pairs, 1);
        assert_eq!(stats.manifold_solves, 4);
        assert!(stats.contact_point_solves >= stats.manifold_solves);
        let before = world.state_fingerprint();
        assert!(world.step_with_stats(-1.).is_err());
        assert_eq!(world.state_fingerprint(), before);
    }

    #[test]
    fn accumulated_forces_act_for_one_complete_step() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let body = RigidBox::new([0.; 3], [1.; 3], 3., Rotation::default()).unwrap();
        world
            .insert(1, body, false, RigidBoxMaterial::default())
            .unwrap();
        let initial = world.state_fingerprint();
        world.apply_force_at(1, [0., 1., 0.], [3., 0., 0.]).unwrap();
        world.apply_force(1, [3., 0., 0.]).unwrap();
        world.apply_torque(1, [0., 2., 0.]).unwrap();
        let pending = world.state_fingerprint();
        assert_ne!(initial, pending);
        world.step(0.).unwrap();
        assert!(world.step(f32::NAN).is_err());
        assert_eq!(world.state_fingerprint(), pending);
        world.step(0.05).unwrap();
        close(world.body(1).unwrap().velocity(), [0.1, 0., 0.], 1e-5);
        close(
            world.body(1).unwrap().angular_momentum(),
            [0., 0.1, -0.15],
            1e-5,
        );
        world.step(0.05).unwrap();
        close(world.body(1).unwrap().velocity(), [0.1, 0., 0.], 1e-5);
        close(
            world.body(1).unwrap().angular_momentum(),
            [0., 0.1, -0.15],
            1e-5,
        );
    }

    #[test]
    fn force_errors_and_clearing_preserve_other_bodies() {
        let mut world = RigidBoxWorld::default();
        let body = RigidBox::new([0.; 3], [1.; 3], 3., Rotation::default()).unwrap();
        world
            .insert(1, body.clone(), false, RigidBoxMaterial::default())
            .unwrap();
        world
            .insert(2, body, true, RigidBoxMaterial::default())
            .unwrap();
        world.apply_force(1, [1., 0., 0.]).unwrap();
        let pending = world.state_fingerprint();
        assert!(world.apply_force(1, [f32::NAN, 0., 0.]).is_err());
        assert!(world
            .apply_force_at(1, [f32::INFINITY, 0., 0.], [1.; 3])
            .is_err());
        assert!(world.apply_torque(2, [1.; 3]).is_err());
        assert!(world.clear_forces(3).is_err());
        assert_eq!(world.state_fingerprint(), pending);
        world.clear_forces(1).unwrap();
        assert_ne!(world.state_fingerprint(), pending);
    }

    fn close(a: V, b: V, tolerance: f32) {
        assert!(bounded(sub(a, b), tolerance), "{a:?} != {b:?}");
    }

    #[test]
    fn closest_box_witnesses_include_edge_edge_features() {
        let a = body([0.; 3], [2., 0.1, 0.1]);
        let b = RigidBox::new(
            [0., 1., 0.],
            [2., 0.1, 0.1],
            3.,
            Rotation::from_scaled_axis([0., std::f32::consts::FRAC_PI_2, 0.]).unwrap(),
        )
        .unwrap();
        let points = a.closest_box_points(&b).unwrap();
        assert!((points.distance - 0.8).abs() < 1e-5);
        assert!(points.on_self[0].abs() < 0.2);
        assert!(points.on_other[2].abs() < 0.2);
        close(
            a.closest_point(points.on_self).unwrap(),
            points.on_self,
            1e-5,
        );
        close(
            b.closest_point(points.on_other).unwrap(),
            points.on_other,
            1e-5,
        );
        assert!((b.closest_box_points(&a).unwrap().distance - points.distance).abs() < 1e-5);
        assert!(a.closest_box_points(&a).is_none());
    }

    #[test]
    fn segment_witnesses_handle_parallel_crossing_and_degenerate_edges() {
        let (a, b) = segment_witnesses([-2., 0., 0.], [2., 0., 0.], [-1., 1., 0.], [1., 1., 0.]);
        assert!((dot(sub(a, b), sub(a, b)) - 1.).abs() < 1e-6);
        let (a, b) = segment_witnesses([-1., 0., 0.], [1., 0., 0.], [0., -1., 0.], [0., 1., 0.]);
        close(a, [0.; 3], 1e-6);
        close(b, [0.; 3], 1e-6);
        let (a, b) = segment_witnesses([0.; 3], [0.; 3], [2., 0., 0.], [3., 0., 0.]);
        close(a, [0.; 3], 1e-6);
        close(b, [2., 0., 0.], 1e-6);
    }

    fn body(position: V, extents: V) -> RigidBox {
        RigidBox::new(position, extents, 3., Rotation::default()).unwrap()
    }

    #[test]
    fn inertia_and_offset_impulses_respect_orientation() {
        let rotation = Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap();
        let mut b = RigidBox::new([0.; 3], [1., 2., 3.], 3., rotation).unwrap();
        b.set_angular_velocity([1., 2., 3.]).unwrap();
        close(b.angular_velocity(), [1., 2., 3.], 1e-5);
        b.set_angular_velocity([0.; 3]).unwrap();
        b.apply_impulse_at([0., 1., 0.], [3., 0., 0.]).unwrap();
        close(b.velocity(), [1., 0., 0.], 1e-5);
        close(b.angular_momentum(), [0., 0., -3.], 1e-5);
        close(b.angular_velocity(), [0., 0., -0.6], 1e-5);
    }

    #[test]
    fn free_rotation_preserves_world_momentum_and_normalizes_pose() {
        let mut b = body([0.; 3], [1., 2., 3.]);
        b.set_velocity([1., 0., 0.]).unwrap();
        b.set_angular_velocity([1., 2., 3.]).unwrap();
        let momentum = b.angular_momentum();
        let energy = dot(momentum, b.angular_velocity()) * 0.5;
        for _ in 0..1000 {
            b.advance(0.001).unwrap();
        }
        close(b.position(), [1., 0., 0.], 2e-5);
        close(b.angular_momentum(), momentum, 0.);
        assert!((dot(momentum, b.angular_velocity()) * 0.5 - energy).abs() < 0.002);
        let q = b.rotation().xyzw();
        assert!((q.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-5);
    }

    #[test]
    fn rotated_bounds_overlap_and_rays_follow_box_axes() {
        let rotation = Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap();
        let a = RigidBox::new([0.; 3], [2., 0.5, 0.5], 1., rotation).unwrap();
        let (min, max) = a.bounds();
        close(min, [-0.5, -2., -0.5], 1e-5);
        close(max, [0.5, 2., 0.5], 1e-5);
        let b = body([0., 2.25, 0.], [0.5; 3]);
        let hit = a.overlap(&b).unwrap();
        close(hit.normal, [0., -1., 0.], 1e-5);
        assert!((hit.penetration - 0.25).abs() < 1e-5);
        assert!(a.overlap(&body([2., 0., 0.], [0.5; 3])).is_none());
        let ray = a.raycast([3., 0., 0.], [-2., 0., 0.], 5.).unwrap().unwrap();
        assert!((ray.distance - 2.5).abs() < 1e-5);
        close(ray.normal, [1., 0., 0.], 1e-5);
        assert!(a.raycast([3., 0., 0.], [1., 0., 0.], 5.).unwrap().is_none());
        assert_eq!(
            a.raycast([0.; 3], [1., 0., 0.], 5.)
                .unwrap()
                .unwrap()
                .distance,
            0.
        );
    }

    #[test]
    fn edge_axes_reject_boxes_that_overlap_on_all_face_axes() {
        let rotation = Rotation::from_scaled_axis([0.7, 0.9, 0.4]).unwrap();
        let a = body([0.; 3], [2., 0.25, 0.25]);
        let mut found = false;
        for y in 1..20 {
            for z in 1..20 {
                let b = RigidBox::new(
                    [0., y as f32 * 0.1, z as f32 * 0.1],
                    [2., 0.25, 0.25],
                    3.,
                    rotation,
                )
                .unwrap();
                let delta = sub(a.position, b.position);
                let face_overlap = a.axes().into_iter().chain(b.axes()).all(|axis| {
                    dot(delta, axis).abs()
                        <= a.radius_on(axis, a.axes()) + b.radius_on(axis, b.axes())
                });
                if face_overlap && a.overlap(&b).is_none() {
                    assert!(b.overlap(&a).is_none());
                    found = true;
                }
            }
        }
        assert!(found, "fixture must exercise an edge separating axis");
    }

    #[test]
    fn contact_impulses_conserve_linear_and_angular_momentum() {
        let mut a = body([-1., 0., 0.], [1.; 3]);
        let mut b = body([1., 0., 0.], [1.; 3]);
        a.set_velocity([2., 0., 0.]).unwrap();
        b.set_velocity([-1., 0., 0.]).unwrap();
        let point = [0., 0.5, 0.];
        let total = |a: &RigidBox, b: &RigidBox| {
            add(
                add(
                    a.angular_momentum(),
                    cross(a.position(), scale(a.velocity(), a.mass)),
                ),
                add(
                    b.angular_momentum(),
                    cross(b.position(), scale(b.velocity(), b.mass)),
                ),
            )
        };
        let before = total(&a, &b);
        assert!(a.resolve_contact(&mut b, point, [-1., 0., 0.], 1.).unwrap());
        close(total(&a, &b), before, 1e-5);
        close(add(a.velocity(), b.velocity()), [1., 0., 0.], 1e-5);
        assert!(a.angular_velocity()[2].abs() > 0.);
        assert!(!a.resolve_contact(&mut b, point, [-1., 0., 0.], 1.).unwrap());
    }

    #[test]
    fn invalid_updates_leave_body_unchanged() {
        let mut a = body([0.; 3], [1.; 3]);
        let before = a.clone();
        assert!(a.set_velocity([f32::NAN, 0., 0.]).is_err());
        assert!(a.set_angular_velocity([1001., 0., 0.]).is_err());
        assert!(a
            .apply_impulse_at([0.; 3], [f32::INFINITY, 0., 0.])
            .is_err());
        assert!(a.advance(-1.).is_err());
        assert!(a.raycast([0.; 3], [0.; 3], 1.).is_err());
        assert_eq!(a, before);
        assert!(RigidBox::new([0.; 3], [0.; 3], 1., Rotation::default()).is_err());
    }

    #[test]
    fn sphere_contacts_cover_faces_corners_and_interior() {
        let rotation = Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap();
        let b = RigidBox::new([1., 0., 0.], [2., 0.5, 0.5], 1., rotation).unwrap();
        close(b.closest_point([3., 0., 0.]).unwrap(), [1.5, 0., 0.], 1e-5);
        let face = b.sphere_contact([2., 0., 0.], 0.75).unwrap().unwrap();
        close(face.normal, [1., 0., 0.], 1e-5);
        assert!((face.penetration - 0.25).abs() < 1e-5);
        let inside = b.sphere_contact([1., 0., 0.], 0.25).unwrap().unwrap();
        assert!((inside.penetration - 0.75).abs() < 1e-5);
        assert!(b.sphere_contact([5., 5., 0.], 1.).unwrap().is_none());
        assert!(b.sphere_contact([2., 3., 0.], 1.2).unwrap().is_some());
        assert!(b.sphere_contact([0.; 3], f32::NAN).is_err());
    }

    #[test]
    fn static_contact_applies_friction_and_angular_impulse() {
        let mut b = body([0., 1., 0.], [1.; 3]);
        b.set_velocity([2., -3., 0.]).unwrap();
        assert!(b
            .resolve_static_contact([0., 0., 0.], [0., 1., 0.], 0., 0.5)
            .unwrap());
        assert!(b.velocity()[0] < 2.);
        assert!(b.angular_velocity()[2].abs() > 0.);
        let before = b.angular_momentum();
        b.apply_angular_impulse([1., 0., 0.]).unwrap();
        close(b.angular_momentum(), add(before, [1., 0., 0.]), 1e-5);
        let before = b.clone();
        assert!(b.resolve_static_contact([0.; 3], [0.; 3], 0., 0.).is_err());
        assert_eq!(b, before);
    }

    #[test]
    fn dynamic_friction_dissipates_energy_and_preserves_momentum() {
        let mut a = body([-1., 0., 0.], [1.; 3]);
        let mut b = body([1., 0., 0.], [1.; 3]);
        a.set_velocity([1., 2., 0.]).unwrap();
        b.set_velocity([-1., -2., 0.]).unwrap();
        let energy = |b: &RigidBox| {
            0.5 * (b.mass * dot(b.velocity(), b.velocity())
                + dot(b.angular_momentum(), b.angular_velocity()))
        };
        let before = energy(&a) + energy(&b);
        assert!(a
            .resolve_contact_with_friction(&mut b, [0.; 3], [-1., 0., 0.], 1., 0.5)
            .unwrap());
        close(add(a.velocity(), b.velocity()), [0.; 3], 1e-5);
        assert!(energy(&a) + energy(&b) < before);
        assert!(a.angular_momentum()[2].abs() > 0.);
        let original = (a.clone(), b.clone());
        assert!(a
            .resolve_contact_with_friction(&mut b, [0.; 3], [1., 0., 0.], 0., f32::NAN)
            .is_err());
        assert_eq!((a, b), original);
    }

    #[test]
    fn manifold_retains_face_corners_and_rejects_separation() {
        let a = body([0., 1.5, 0.], [1.; 3]);
        let b = body([0.; 3], [1.; 3]);
        let manifold = a.manifold(&b).unwrap();
        close(manifold.contact.normal, [0., 1., 0.], 1e-5);
        assert!((manifold.contact.penetration - 0.5).abs() < 1e-5);
        assert_eq!(manifold.points.len(), 4);
        for p in manifold.points {
            assert!((p[1] - 0.75).abs() < 1e-5);
            assert!((p[0].abs() - 1.).abs() < 1e-5);
            assert!((p[2].abs() - 1.).abs() < 1e-5);
        }
        assert!(a.manifold(&body([0., -3., 0.], [1.; 3])).is_none());
    }

    #[test]
    fn rotated_manifold_is_bounded_and_lies_on_contact_plane() {
        let a = body([0., 1.8, 0.], [1.; 3]);
        let b = RigidBox::new(
            [0.; 3],
            [1.; 3],
            3.,
            Rotation::from_scaled_axis([0., 0.4, 0.]).unwrap(),
        )
        .unwrap();
        let m = a.manifold(&b).unwrap();
        assert!(!m.points.is_empty() && m.points.len() <= 4);
        for p in m.points {
            assert!((dot(p, m.contact.normal) - 0.9).abs() < 1e-5);
        }
    }

    #[test]
    fn rigid_world_drops_and_settles_a_box_on_a_fixed_floor() {
        let mut world = RigidBoxWorld::default();
        let material = RigidBoxMaterial::default();
        world
            .insert(1, body([0., -0.5, 0.], [5., 0.5, 5.]), true, material)
            .unwrap();
        world
            .insert(2, body([0., 2., 0.], [0.5; 3]), false, material)
            .unwrap();
        for _ in 0..240 {
            world.step(1. / 120.).unwrap();
        }
        let falling = world.body(2).unwrap();
        assert!((falling.position()[1] - 0.5).abs() < 0.02, "{falling:?}");
        assert!(falling.velocity()[1].abs() < 0.05, "{falling:?}");
        close(world.body(1).unwrap().position(), [0., -0.5, 0.], 0.);
    }

    #[test]
    fn world_contact_snapshot_is_ordered_and_omits_fixed_pairs() {
        let mut world = RigidBoxWorld::default();
        let material = RigidBoxMaterial::default();
        world
            .insert(9, body([0.; 3], [1.; 3]), true, material)
            .unwrap();
        world
            .insert(3, body([0.5, 0., 0.], [1.; 3]), false, material)
            .unwrap();
        world
            .insert(7, body([1., 0., 0.], [1.; 3]), true, material)
            .unwrap();
        let contacts = world.contacts();
        assert_eq!(
            contacts
                .iter()
                .map(|c| (c.first, c.second))
                .collect::<Vec<_>>(),
            [(3, 7), (3, 9)]
        );
        assert!(contacts
            .iter()
            .all(|c| !c.manifold.points.is_empty() && c.manifold.points.len() <= 4));
        assert_eq!(world.contacts(), contacts);
    }

    #[test]
    fn debug_snapshot_bounds_contacts_without_mutating_world() {
        let mut world = RigidBoxWorld::default();
        for (id, x, fixed) in [(9, 0., true), (3, 0.5, false), (7, 1., true)] {
            world
                .insert(
                    id,
                    body([x, 0., 0.], [1.; 3]),
                    fixed,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        let before = world.state_fingerprint();
        let snapshot = world
            .debug_snapshot(RigidStaticSurfaces::default(), 1)
            .unwrap();
        assert_eq!(snapshot.total_contacts, 2);
        assert_eq!(snapshot.contacts.len(), 1);
        let contact = &snapshot.contacts[0];
        assert_eq!(
            (contact.first, contact.second, contact.source),
            (3, 7, RigidDebugContactSource::Body)
        );
        assert!(contact.penetration > 0. && !contact.points.is_empty());
        assert_eq!(snapshot.kinetic_energy, world.kinetic_energy());
        assert_eq!(before, world.state_fingerprint());
        assert!(world
            .debug_snapshot(RigidStaticSurfaces::default(), 0)
            .is_err());
        assert!(world
            .debug_snapshot(RigidStaticSurfaces::default(), 65_537)
            .is_err());
    }

    #[test]
    fn world_fingerprint_is_ordered_and_detects_motion_changes() {
        let make = |order: [u64; 2]| {
            let mut world = RigidBoxWorld::default();
            for id in order {
                world
                    .insert(
                        id,
                        body([id as f32 * 4., 0., 0.], [1.; 3]),
                        false,
                        RigidBoxMaterial::default(),
                    )
                    .unwrap();
            }
            world
        };
        let mut a = make([1, 2]);
        let mut b = make([2, 1]);
        assert_eq!(a.state_fingerprint(), b.state_fingerprint());
        a.step(1. / 60.).unwrap();
        b.step(1. / 60.).unwrap();
        assert_eq!(a.state_fingerprint(), b.state_fingerprint());
        b.set_body_velocity(1, [1., 0., 0.]).unwrap();
        assert_ne!(a.state_fingerprint(), b.state_fingerprint());
    }

    #[test]
    fn rigid_distance_limit_can_use_either_fixed_anchor() {
        for anchor_id in [1, 2] {
            let dynamic_id = 3 - anchor_id;
            let mut world = RigidBoxWorld::default();
            world.set_gravity([0.; 3]).unwrap();
            world
                .insert(anchor_id, body([0.; 3], [0.1; 3]), true, Default::default())
                .unwrap();
            let mut moving = body([4., 0., 0.], [0.1; 3]);
            moving.set_velocity([2., 0., 0.]).unwrap();
            world
                .insert(dynamic_id, moving, false, Default::default())
                .unwrap();
            world
                .add_distance_limit(crate::DistanceLimitJoint {
                    a: 1,
                    b: 2,
                    min_distance: 1.,
                    max_distance: 2.,
                })
                .unwrap();
            world.step(1. / 60.).unwrap();
            assert_eq!(world.body(anchor_id).unwrap().position(), [0.; 3]);
            assert!((world.body(dynamic_id).unwrap().position()[0] - 2.).abs() < 0.0001);
            assert!(world.body(dynamic_id).unwrap().velocity()[0].abs() < 0.0001);
        }
    }

    #[test]
    fn rigid_distance_limit_rejects_two_fixed_anchors() {
        let mut world = RigidBoxWorld::default();
        for id in [1, 2] {
            world
                .insert(
                    id,
                    body([id as f32 * 10., 0., 0.], [0.1; 3]),
                    true,
                    Default::default(),
                )
                .unwrap();
        }
        assert!(world
            .add_distance_limit(crate::DistanceLimitJoint {
                a: 1,
                b: 2,
                min_distance: 1.,
                max_distance: 2.,
            })
            .is_err());
    }

    #[test]
    fn highest_energy_body_uses_dynamic_bodies_and_stable_ties() {
        let mut world = RigidBoxWorld::default();
        let material = RigidBoxMaterial::default();
        assert!(world.highest_kinetic_energy_body().is_none());
        for id in [3, 2, 1] {
            let mut moving = body([id as f32 * 10., 0., 0.], [1.; 3]);
            if id != 1 {
                moving.set_velocity([2., 0., 0.]).unwrap();
            }
            world.insert(id, moving, id == 1, material).unwrap();
        }
        let (id, energy) = world.highest_kinetic_energy_body().unwrap();
        assert_eq!(id, 2);
        assert!(energy.total() > 0.);
        world.set_body_velocity(3, [4., 0., 0.]).unwrap();
        assert_eq!(world.highest_kinetic_energy_body().unwrap().0, 3);
    }

    #[test]
    fn kinetic_energy_separates_translation_and_rotation() {
        let mut moving = body([0.; 3], [1.; 3]);
        moving.set_velocity([2., 0., 0.]).unwrap();
        moving.set_angular_velocity([0., 2., 0.]).unwrap();
        let energy = moving.kinetic_energy();
        assert!((energy.linear - 6.).abs() < 1e-5);
        assert!((energy.angular - 4.).abs() < 1e-5);
        let mut world = RigidBoxWorld::default();
        world
            .insert(1, moving, false, RigidBoxMaterial::default())
            .unwrap();
        world
            .insert(
                2,
                body([10., 0., 0.], [1.; 3]),
                true,
                RigidBoxMaterial::default(),
            )
            .unwrap();
        assert_eq!(world.kinetic_energy(), energy);
        assert!((energy.total() - 10.).abs() < 1e-5);
    }

    #[test]
    fn contact_tracker_reports_only_changes_in_pair_order() {
        let mut world = RigidBoxWorld::default();
        let material = RigidBoxMaterial::default();
        world
            .insert(2, body([0.; 3], [1.; 3]), false, material)
            .unwrap();
        world
            .insert(1, body([0.5, 0., 0.], [1.; 3]), true, material)
            .unwrap();
        let mut tracker = RigidContactTracker::default();
        assert_eq!(
            tracker.sample(&world),
            [RigidContactTransition::Began(1, 2)]
        );
        assert!(tracker.sample(&world).is_empty());
        world.remove(1).unwrap();
        assert_eq!(
            tracker.sample(&world),
            [RigidContactTransition::Ended(1, 2)]
        );
        assert!(tracker.sample(&world).is_empty());
    }

    #[test]
    fn rigid_world_handles_dynamic_contacts_and_rejects_invalid_steps() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let material = RigidBoxMaterial {
            restitution: 1.,
            friction: 0.,
        };
        let mut a = body([-0.99, 0., 0.], [1.; 3]);
        let mut b = body([0.99, 0., 0.], [1.; 3]);
        a.set_velocity([1., 0., 0.]).unwrap();
        b.set_velocity([-1., 0., 0.]).unwrap();
        world.insert(2, b, false, material).unwrap();
        world.insert(1, a, false, material).unwrap();
        assert!(world
            .insert(1, body([0.; 3], [1.; 3]), false, material)
            .is_err());
        let before = world.body(1).unwrap().clone();
        assert!(world.step(f32::NAN).is_err());
        assert_eq!(world.body(1).unwrap(), &before);
        world.step(1. / 120.).unwrap();
        assert!(world.body(1).unwrap().velocity()[0] < 0.);
        assert!(world.body(2).unwrap().velocity()[0] > 0.);
        close(
            add(
                world.body(1).unwrap().velocity(),
                world.body(2).unwrap().velocity(),
            ),
            [0.; 3],
            1e-5,
        );
    }

    #[test]
    fn kinematic_sweep_detects_a_rotating_rod_before_its_endpoint() {
        let mut rod = body([0.; 3], [2., 0.1, 0.1]);
        rod.set_angular_velocity([0., 0., std::f32::consts::FRAC_PI_2])
            .unwrap();
        let target = body([0., 1.5, 0.], [0.2; 3]);
        assert!(rod.sweep_translation(&target, 1.).unwrap().is_none());
        let hit = rod.sweep_kinematic(&target, 1.).unwrap().unwrap();
        assert!(!hit.initial_overlap && hit.time > 0. && hit.time < 1.);
        let mut pose = rod.clone();
        pose.rotation = pose
            .rotation
            .advance_world(rod.angular_velocity(), hit.time)
            .unwrap();
        assert!(pose.separating_gap(&target).0 <= 1.1e-4);
        assert!(rod
            .sweep_kinematic(&target, hit.time * 0.5)
            .unwrap()
            .is_none());
        assert!(rod.sweep_kinematic(&target, f32::NAN).is_err());
    }

    #[test]
    fn kinematic_sweep_matches_linear_time_and_reports_initial_overlap() {
        let mut a = body([-5., 0., 0.], [1.; 3]);
        let b = body([0.; 3], [1.; 3]);
        a.set_velocity([10., 0., 0.]).unwrap();
        let linear = a.sweep_translation(&b, 1.).unwrap().unwrap();
        let motion = a.sweep_kinematic(&b, 1.).unwrap().unwrap();
        assert!((linear.time - motion.time).abs() < 2e-5);
        close(linear.normal, motion.normal, 1e-5);
        let overlap = body([0.5, 0., 0.], [1.; 3])
            .sweep_kinematic(&b, 0.)
            .unwrap()
            .unwrap();
        assert!(overlap.initial_overlap);
        assert_eq!(overlap.time, 0.);
    }

    #[test]
    fn free_motion_sweep_follows_asymmetric_midpoint_rotation() {
        let mut rod = RigidBox::new([0.; 3], [2., 0.35, 0.2], 2., Rotation::default()).unwrap();
        rod.set_angular_velocity([1., 2., 3.]).unwrap();
        let mut pose = rod.clone();
        for _ in 0..30 {
            pose.advance(0.01).unwrap();
        }
        let target_position = add(pose.position, pose.rotation.rotate_vector([1.8, 0., 0.]));
        let target = RigidBox::new(target_position, [0.12; 3], 1., Rotation::default()).unwrap();
        let hit = rod.sweep_free_motion(&target, 0.3).unwrap().unwrap();
        assert!(hit.time > 0. && hit.time <= 0.3);
        assert!(!hit.initial_overlap);
        let reverse = target.sweep_free_motion(&rod, 0.3).unwrap().unwrap();
        assert!((hit.time - reverse.time).abs() < 1e-5);
        close(hit.normal, scale(reverse.normal, -1.), 1e-4);
        assert!(rod
            .sweep_free_motion(&target, hit.time * 0.5)
            .unwrap()
            .is_none());
        assert_eq!(rod.position(), [0.; 3]);
        assert!(
            (dot(
                sub(pose.angular_velocity(), rod.angular_velocity()),
                sub(pose.angular_velocity(), rod.angular_velocity())
            ))
            .sqrt()
                > 0.1
        );
    }

    #[test]
    fn free_motion_sweep_handles_linear_overlap_and_budget_errors() {
        let mut a = RigidBox::new([0.; 3], [0.5; 3], 1., Rotation::default()).unwrap();
        let b = RigidBox::new([3., 0., 0.], [0.5; 3], 1., Rotation::default()).unwrap();
        a.set_velocity([4., 0., 0.]).unwrap();
        let linear = a.sweep_translation(&b, 1.).unwrap().unwrap();
        let free = a.sweep_free_motion(&b, 1.).unwrap().unwrap();
        assert!((linear.time - free.time).abs() < 1e-4);
        assert!(
            a.sweep_free_motion(&a, 0.)
                .unwrap()
                .unwrap()
                .initial_overlap
        );
        assert!(a.sweep_free_motion(&b, f32::NAN).is_err());
        a.set_angular_velocity([0., 0., 100.]).unwrap();
        assert!(a.sweep_free_motion(&b, 1.).is_err());
    }

    #[test]
    fn free_motion_contact_returns_center_of_face_patch() {
        let mut a = body([0.; 3], [0.5; 3]);
        let b = body([3., 0., 0.], [0.5; 3]);
        a.set_velocity([4., 0., 0.]).unwrap();
        let contact = a.sweep_free_motion_contact(&b, 1.).unwrap().unwrap();
        let hit = a.sweep_free_motion(&b, 1.).unwrap().unwrap();
        assert_eq!(contact.hit, hit);
        close(contact.point, [2.5, 0., 0.], 0.001);
        let overlap = b.sweep_free_motion_contact(&b, 0.).unwrap().unwrap();
        assert!(overlap.hit.initial_overlap);
        assert!(overlap.point.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn rotating_sweep_contact_uses_the_midpoint_trajectory() {
        let mut rod = body([0.; 3], [2., 0.3, 0.2]);
        rod.set_angular_velocity([0.4, 1., 2.]).unwrap();
        let target = body([0., 1.5, 0.], [0.3; 3]);
        let hit = rod.sweep_free_motion(&target, 0.7).unwrap().unwrap();
        let contact = rod
            .sweep_free_motion_contact(&target, 0.7)
            .unwrap()
            .unwrap();
        assert_eq!(contact.hit, hit);
        assert!(contact.point.iter().all(|v| v.is_finite()));
        close(
            target.closest_point(contact.point).unwrap(),
            contact.point,
            0.001,
        );
    }

    #[test]
    fn sweep_contact_can_resolve_a_fast_box_against_a_thin_wall() {
        let mut moving = body([-5., 0., 0.], [0.25; 3]);
        let wall = body([0.; 3], [0.05, 4., 4.]);
        moving.set_velocity([100., 0., 0.]).unwrap();
        let contact = moving
            .sweep_free_motion_contact(&wall, 0.1)
            .unwrap()
            .unwrap();
        assert!(contact.hit.time > 0. && contact.hit.time < 0.1);
        moving.advance(contact.hit.time).unwrap();
        assert!(moving
            .resolve_static_contact(contact.point, contact.hit.normal, 1., 0.)
            .unwrap());
        moving.advance(0.1 - contact.hit.time).unwrap();
        assert!(moving.position()[0] < -5.);
        assert!(moving.velocity()[0] < -99.);
        close(moving.angular_velocity(), [0.; 3], 0.001);
    }

    #[test]
    fn world_free_motion_sweep_uses_stable_body_order() {
        let mut world = RigidBoxWorld::default();
        let mut moving = RigidBox::new([0.; 3], [0.5; 3], 1., Rotation::default()).unwrap();
        moving.set_velocity([4., 0., 0.]).unwrap();
        let target = RigidBox::new([3., 0., 0.], [0.5; 3], 1., Rotation::default()).unwrap();
        let material = RigidBoxMaterial::default();
        world.insert(8, target.clone(), true, material).unwrap();
        world.insert(2, target, true, material).unwrap();
        world.insert(5, moving, false, material).unwrap();
        let hit = world.sweep_free_motion(5, 1.).unwrap().unwrap();
        assert_eq!(hit.body, 2);
        assert!((hit.hit.time - 0.5).abs() < 1e-4);
        let contact = world.sweep_free_motion_contact(5, 1.).unwrap().unwrap();
        assert_eq!(contact.body, 2);
        assert_eq!(contact.contact.hit, hit.hit);
        close(contact.contact.point, [2.5, 0., 0.], 0.001);
        assert!(world.sweep_free_motion(99, 1.).is_err());
        assert!(world.sweep_free_motion_contact(99, 1.).is_err());
        assert!(world.sweep_free_motion(5, f32::INFINITY).is_err());
    }

    #[test]
    fn swept_sphere_rejection_preserves_rotating_box_hits() {
        let mut seed = 12345u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16_777_216.
        };
        let mut rejected = 0;
        let mut hits = 0;
        for _ in 0..500 {
            let mut make = || {
                let position = std::array::from_fn(|_| (random() - 0.5) * 12.);
                let extents = std::array::from_fn(|_| 0.1 + random() * 1.5);
                let rotation =
                    Rotation::from_scaled_axis(std::array::from_fn(|_| random() * 3.)).unwrap();
                let mut body = RigidBox::new(position, extents, 1., rotation).unwrap();
                body.set_velocity(std::array::from_fn(|_| (random() - 0.5) * 12.))
                    .unwrap();
                body.set_angular_velocity(std::array::from_fn(|_| (random() - 0.5) * 4.))
                    .unwrap();
                body
            };
            let a = make();
            let b = make();
            let possible = a.may_touch_during_motion(&b, 0.5);
            if !possible {
                rejected += 1;
                let exact_test = a.sweep_with_angular_velocities(
                    &b,
                    0.5,
                    a.angular_velocity(),
                    b.angular_velocity(),
                );
                assert!(matches!(exact_test, Ok(None)));
            } else if matches!(a.sweep_kinematic(&b, 0.5), Ok(Some(_))) {
                hits += 1;
            }
        }
        assert!(rejected > 100 && hits > 10);
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn swept_sphere_rejection_benchmark() {
        let mut a = body([0.; 3], [1.; 3]);
        a.set_angular_velocity([1., 2., 3.]).unwrap();
        let targets: Vec<_> = (0..1_000)
            .map(|i| body([20. + i as f32, 0., 0.], [1.; 3]))
            .collect();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            for b in &targets {
                std::hint::black_box(a.sweep_kinematic(b, 0.1).unwrap());
            }
        }
        let filtered = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            for b in &targets {
                std::hint::black_box(
                    a.sweep_with_angular_velocities(
                        b,
                        0.1,
                        a.angular_velocity(),
                        b.angular_velocity(),
                    )
                    .unwrap(),
                );
            }
        }
        eprintln!(
            "10,000 separated sweeps: filtered {filtered:?}, SAT {0:?}",
            start.elapsed()
        );
    }

    #[test]
    fn world_kinematic_sweep_orders_equal_time_hits_by_id() {
        let mut world = RigidBoxWorld::default();
        let material = RigidBoxMaterial::default();
        let mut moving = body([-5., 0., 0.], [0.5; 3]);
        moving.set_velocity([10., 0., 0.]).unwrap();
        world.insert(4, moving, false, material).unwrap();
        for id in [3, 1, 2] {
            world
                .insert(id, body([0.; 3], [0.5; 3]), true, material)
                .unwrap();
        }
        let hit = world.sweep_kinematic(4, 1.).unwrap().unwrap();
        assert_eq!(hit.body, 1);
        assert!((hit.hit.time - 0.4).abs() < 2e-5);
        assert!(world.sweep_kinematic(99, 1.).is_err());
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn kinematic_sweep_benchmark() {
        let mut rod = body([0.; 3], [2., 0.1, 0.1]);
        rod.set_angular_velocity([0., 0., 1.5]).unwrap();
        let target = body([0., 1.5, 0.], [0.2; 3]);
        let start = std::time::Instant::now();
        for _ in 0..10_000 {
            std::hint::black_box(rod.sweep_kinematic(&target, 1.).unwrap().unwrap());
        }
        eprintln!(
            "10,000 rotating rod kinematic sweeps: {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn capsule_sweep_hits_segment_middle_and_handles_initial_contact() {
        let b = body([0.; 3], [1.; 3]);
        let hit = b
            .sweep_capsule_translation([5., -3., 0.], [5., 3., 0.], [-10., 0., 0.], 0.5, 1.)
            .unwrap()
            .unwrap();
        assert!((hit.time - 0.35).abs() < 1e-5);
        close(hit.normal, [1., 0., 0.], 1e-5);
        assert_eq!(
            b.sweep_capsule_translation([1.5, -3., 0.], [1.5, 3., 0.], [-1., 0., 0.], 0.5, 1.)
                .unwrap()
                .unwrap()
                .time,
            0.
        );
        assert!(b
            .sweep_capsule_translation([1.5, -3., 0.], [1.5, 3., 0.], [1., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        assert!(b
            .sweep_capsule_translation([1.4, -3., 0.], [1.4, 3., 0.], [-1., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        assert!(b
            .sweep_capsule_translation([5., -3., 1.6], [5., 3., 1.6], [-10., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
    }

    #[test]
    fn capsule_sweep_matches_sphere_and_respects_box_motion_rotation() {
        let mut b = RigidBox::new(
            [0.; 3],
            [2., 0.5, 0.5],
            3.,
            Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap(),
        )
        .unwrap();
        b.set_velocity([2., 0., 0.]).unwrap();
        for p in [[3., 0., 0.], [3., 1.9, 0.6], [3., 2.4, 0.9]] {
            let sphere = b
                .sweep_sphere_translation(p, [-3., 0., 0.], 0.5, 1.)
                .unwrap();
            let capsule = b
                .sweep_capsule_translation(p, p, [-3., 0., 0.], 0.5, 1.)
                .unwrap();
            assert_eq!(sphere.is_some(), capsule.is_some());
            if let (Some(s), Some(c)) = (sphere, capsule) {
                assert!((s.time - c.time).abs() < 1e-5);
                close(s.normal, c.normal, 1e-5);
                close(s.point, c.point, 1e-5);
            }
        }
        assert!(b
            .sweep_capsule_translation([0.; 3], [0.; 3], [0.; 3], f32::NAN, 1.)
            .is_err());
    }

    #[test]
    fn world_capsule_sweep_respects_exclusion_and_membership() {
        let mut world = RigidBoxWorld::default();
        for (id, x) in [(3, 0.), (1, 0.), (2, 3.)] {
            world
                .insert(
                    id,
                    body([x, 0., 0.], [1.; 3]),
                    true,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        world
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: u32::MAX,
                },
            )
            .unwrap();
        let args = ([6., -2., 0.], [6., 2., 0.], [-10., 0., 0.]);
        let hit = world
            .sweep_capsule_translation(args.0, args.1, args.2, 0.5, 1., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 2);
        let hit = world
            .sweep_capsule_filtered(args.0, args.1, args.2, 0.5, 1., None, 1)
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 1);
        let hit = world
            .sweep_capsule_translation(args.0, args.1, args.2, 0.5, 1., Some(2))
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 1);
        assert!(RigidBoxWorld::default()
            .sweep_capsule_filtered(args.0, args.1, args.2, f32::NAN, 1., None, 0)
            .is_err());
    }

    #[test]
    fn capsule_contacts_resolve_intersecting_axes_and_rounded_edges() {
        let b = body([0.; 3], [1.; 3]);
        let edge = b
            .capsule_contact([1.3, 1.4, -2.], [1.3, 1.4, 2.], 0.6)
            .unwrap()
            .unwrap();
        assert!((edge.penetration - 0.1).abs() < 1e-5);
        close(edge.normal, [0.6, 0.8, 0.], 1e-5);
        assert!(b
            .capsule_contact([1.3, 1.4, -2.], [1.3, 1.4, 2.], 0.4)
            .unwrap()
            .is_none());
        for (start, end) in [
            ([-2., 0., 0.], [2., 0., 0.]),
            ([-2., -2., 0.], [2., 2., 0.]),
            ([0., 0., 0.], [0., 0., 0.]),
            ([0.7, -2., 0.3], [0.7, 2., 0.3]),
        ] {
            let contact = b.capsule_contact(start, end, 0.25).unwrap().unwrap();
            let offset = scale(contact.normal, contact.penetration + 0.001);
            assert!(b
                .capsule_contact(add(start, offset), add(end, offset), 0.25)
                .unwrap()
                .is_none());
        }
        assert!(b.capsule_contact([0.; 3], [0.; 3], f32::NAN).is_err());
    }

    #[test]
    fn world_capsule_contacts_respect_filters_and_body_order() {
        let mut world = RigidBoxWorld::default();
        for id in [3, 1, 2] {
            world
                .insert(
                    id,
                    body([0.; 3], [1.; 3]),
                    true,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        world
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: u32::MAX,
                },
            )
            .unwrap();
        let hits = world
            .capsule_contacts([1.1, -2., 0.], [1.1, 2., 0.], 0.2, Some(1), Some(1))
            .unwrap();
        assert_eq!(hits.iter().map(|h| h.body).collect::<Vec<_>>(), vec![3]);
        assert!(RigidBoxWorld::default()
            .capsule_contacts([0.; 3], [0.; 3], f32::NAN, None, None)
            .is_err());
    }

    #[test]
    fn capsule_all_orders_hits_and_filters_membership() {
        let mut world = RigidBoxWorld::default();
        for (id, x) in [(4, 0.), (2, 3.), (1, 0.), (3, -3.)] {
            world
                .insert(
                    id,
                    body([x, 0., 0.], [1.; 3]),
                    true,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        world
            .set_collision_filter(
                2,
                RigidCollisionFilter {
                    membership: 2,
                    mask: u32::MAX,
                },
            )
            .unwrap();
        let query = |exclude, mask| {
            world
                .sweep_capsule_all(
                    [7., -2., 0.],
                    [7., 2., 0.],
                    [-15., 0., 0.],
                    0.5,
                    1.,
                    exclude,
                    mask,
                )
                .unwrap()
                .into_iter()
                .map(|h| h.body)
                .collect::<Vec<_>>()
        };
        assert_eq!(query(None, None), vec![2, 1, 4, 3]);
        assert_eq!(query(Some(1), Some(1)), vec![4, 3]);
        let spheres = world
            .sweep_sphere_all([7., 0., 0.], [-15., 0., 0.], 0.5, 1., None, None)
            .unwrap();
        assert_eq!(
            spheres.iter().map(|h| h.body).collect::<Vec<_>>(),
            vec![2, 1, 4, 3]
        );
        let filtered = world
            .sweep_sphere_all([7., 0., 0.], [-15., 0., 0.], 0.5, 1., Some(1), Some(1))
            .unwrap();
        assert_eq!(
            filtered.iter().map(|h| h.body).collect::<Vec<_>>(),
            vec![4, 3]
        );
        assert!(world
            .sweep_capsule_all([0.; 3], [0.; 3], [0.; 3], 0.5, f32::NAN, None, None)
            .is_err());
    }

    #[test]
    fn capsule_sweeps_agree_with_sampled_segment_distances() {
        let b = body([0.; 3], [1.; 3]);
        for i in 0..24 {
            let y = i as f32 * 0.17 - 2.;
            let start = [4., y, -0.7];
            let end = [4.5, y + 1.3, 1.8];
            let velocity = [-8., 0.3, 0.1];
            let hit = b
                .sweep_capsule_translation(start, end, velocity, 0.3, 1.)
                .unwrap();
            let mut sampled = None;
            'times: for tick in 0..=500 {
                let t = tick as f32 / 500.;
                for step in 0..=100 {
                    let u = step as f32 / 100.;
                    let p: [f32; 3] = std::array::from_fn(|k| {
                        start[k] + (end[k] - start[k]) * u + velocity[k] * t
                    });
                    let d: f32 = p.iter().map(|x| (x - x.clamp(-1., 1.)).powi(2)).sum();
                    if d < 0.09 {
                        sampled = Some(t);
                        break 'times;
                    }
                }
            }
            if let Some(t) = sampled {
                let hit = hit.expect("sampled collision must be found");
                assert!(hit.time <= t + 1e-5 && t - hit.time < 0.006);
            } else {
                assert!(hit.is_none());
            }
        }
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn capsule_sweep_benchmark() {
        let b = body([0.; 3], [1.; 3]);
        for (label, z) in [("rejected", 5.), ("contact", 0.)] {
            let start = std::time::Instant::now();
            for _ in 0..10_000 {
                std::hint::black_box(
                    b.sweep_capsule_translation([5., -2., z], [5., 2., z], [-10., 0., 0.], 0.5, 1.)
                        .unwrap(),
                );
            }
            eprintln!("10,000 capsule sweeps ({label}): {:?}", start.elapsed());
        }
    }

    #[test]
    fn sphere_sweep_hits_faces_and_rounded_corners_without_false_positives() {
        let b = body([0.; 3], [1.; 3]);
        let face = b
            .sweep_sphere_translation([5., 0., 0.], [-10., 0., 0.], 0.5, 1.)
            .unwrap()
            .unwrap();
        assert!((face.time - 0.35).abs() < 1e-5);
        close(face.point, [1., 0., 0.], 1e-5);
        close(face.normal, [1., 0., 0.], 1e-5);
        assert!(b
            .sweep_sphere_translation([-3., 1.45, 1.45], [10., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        let corner = b
            .sweep_sphere_translation([3., 1.3, 1.3], [-10., 0., 0.], 0.5, 1.)
            .unwrap()
            .unwrap();
        assert!((corner.time - (2. - 0.07f32.sqrt()) / 10.).abs() < 1e-5);
        close(corner.normal, [0.07f32.sqrt() / 0.5, 0.6, 0.6], 1e-5);
    }

    #[test]
    fn sphere_sweep_handles_box_motion_rotation_and_initial_overlap() {
        let mut b = RigidBox::new(
            [0.; 3],
            [2., 0.5, 0.5],
            3.,
            Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap(),
        )
        .unwrap();
        b.set_velocity([2., 0., 0.]).unwrap();
        let hit = b
            .sweep_sphere_translation([3., 0., 0.], [-3., 0., 0.], 0.5, 1.)
            .unwrap()
            .unwrap();
        assert!((hit.time - 0.4).abs() < 1e-5);
        close(hit.point, [1.3, 0., 0.], 1e-5);
        assert!(b
            .sweep_sphere_translation([0.; 3], [1., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        assert!(b
            .sweep_sphere_translation([3., 0., 0.], [0.; 3], f32::NAN, 1.)
            .is_err());
    }

    #[test]
    fn sphere_sweeps_agree_with_dense_distance_samples() {
        let b = RigidBox::new(
            [0.; 3],
            [1., 0.7, 1.3],
            3.,
            Rotation::from_scaled_axis([0.3, 0.5, 0.2]).unwrap(),
        )
        .unwrap();
        for i in 0..64 {
            let angle = i as f32 * std::f32::consts::TAU / 64.;
            let (s, c) = angle.sin_cos();
            let start = [4. * c, (i as f32 * 0.7).sin() * 2., 4. * s];
            let velocity = scale(start, -8.);
            let hit = b
                .sweep_sphere_translation(start, velocity, 0.25, 0.25)
                .unwrap();
            let mut sampled = None;
            for step in 0..=1000 {
                let t = step as f32 * 0.00025;
                let p = add(start, scale(velocity, t));
                let nearest = b.closest_point(p).unwrap();
                if dot(sub(p, nearest), sub(p, nearest)) < 0.25 * 0.25 {
                    sampled = Some(t);
                    break;
                }
            }
            if let Some(t) = sampled {
                let hit = hit.expect("sampled overlap must have an earlier sweep hit");
                assert!(hit.time <= t + 1e-5);
                let p = add(start, scale(velocity, hit.time));
                assert!((dot(sub(p, hit.point), sub(p, hit.point)).sqrt() - 0.25).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn sphere_sweep_distinguishes_inward_touch_from_departure() {
        let b = body([0.; 3], [1.; 3]);
        let hit = b
            .sweep_sphere_translation([1.5, 0., 0.], [-1., 0., 0.], 0.5, 1.)
            .unwrap()
            .unwrap();
        assert_eq!(hit.time, 0.);
        assert!(b
            .sweep_sphere_translation([1.5, 0., 0.], [1., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        assert!(b
            .sweep_sphere_translation([1.4, 0., 0.], [-1., 0., 0.], 0.5, 1.)
            .unwrap()
            .is_none());
        assert!(b
            .sweep_sphere_translation([2., 0., 0.], [-1., 0., 0.], 0.5, 0.)
            .unwrap()
            .is_none());
    }

    #[test]
    fn world_sphere_sweep_selects_first_hit_and_excludes_bodies() {
        let mut world = RigidBoxWorld::default();
        for (id, x) in [(3, 0.), (1, 0.), (2, 3.)] {
            world
                .insert(
                    id,
                    body([x, 0., 0.], [1.; 3]),
                    true,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        let hit = world
            .sweep_sphere_translation([6., 0., 0.], [-10., 0., 0.], 0.5, 1., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 2);
        let hit = world
            .sweep_sphere_translation([6., 0., 0.], [-10., 0., 0.], 0.5, 1., Some(2))
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 1);
        assert!(world
            .sweep_sphere_translation([0.; 3], [0.; 3], f32::NAN, 1., None)
            .is_err());
    }

    #[test]
    fn translation_sweep_uses_oriented_axes_and_relative_velocity() {
        let mut a = body([-5., 0., 0.], [0.5; 3]);
        a.set_velocity([20., 0., 0.]).unwrap();
        let mut b = RigidBox::new(
            [0.; 3],
            [2., 0.5, 0.5],
            3.,
            Rotation::from_scaled_axis([0., 0., std::f32::consts::FRAC_PI_2]).unwrap(),
        )
        .unwrap();
        b.set_velocity([-5., 0., 0.]).unwrap();
        let hit = a.sweep_translation(&b, 0.5).unwrap().unwrap();
        assert!((hit.time - 0.16).abs() < 1e-5);
        close(hit.normal, [-1., 0., 0.], 1e-5);
        let reverse = b.sweep_translation(&a, 0.5).unwrap().unwrap();
        close(reverse.normal, [1., 0., 0.], 1e-5);
        assert!((hit.time - reverse.time).abs() < 1e-5);
        assert!(a.sweep_translation(&b, 0.1).unwrap().is_none());
        assert!(a.sweep_translation(&b, f32::NAN).is_err());
    }

    #[test]
    fn translation_sweep_handles_touch_overlap_and_sliding() {
        let mut a = body([-2., 0., 0.], [1.; 3]);
        let b = body([0.; 3], [1.; 3]);
        a.set_velocity([1., 0., 0.]).unwrap();
        assert_eq!(a.sweep_translation(&b, 0.5).unwrap().unwrap().time, 0.);
        a.set_velocity([-1., 0., 0.]).unwrap();
        assert!(a.sweep_translation(&b, 0.5).unwrap().is_none());
        a.set_velocity([0., 1., 0.]).unwrap();
        assert!(a.sweep_translation(&b, 0.5).unwrap().is_none());
        let overlapping = body([-1.5, 0., 0.], [1.; 3]);
        assert!(overlapping.sweep_translation(&b, 0.5).unwrap().is_none());
    }

    #[test]
    fn world_sweep_selects_earliest_other_body() {
        let mut world = RigidBoxWorld::default();
        let mut moving = body([-5., 0., 0.], [0.5; 3]);
        moving.set_velocity([20., 0., 0.]).unwrap();
        let material = RigidBoxMaterial::default();
        world.insert(3, moving, false, material).unwrap();
        world
            .insert(2, body([3., 0., 0.], [0.5; 3]), true, material)
            .unwrap();
        world
            .insert(1, body([0.; 3], [0.5; 3]), true, material)
            .unwrap();
        let hit = world.sweep_translation(3, 0.5).unwrap().unwrap();
        assert_eq!(hit.body, 1);
        assert!((hit.hit.time - 0.2).abs() < 1e-5);
        assert!(world.sweep_translation(99, 0.5).is_err());
    }

    #[test]
    fn world_queries_order_ties_and_respect_exclusions() {
        let mut world = RigidBoxWorld::default();
        assert!(world.raycast([0.; 3], [0.; 3], 1., None).is_err());
        assert!(world.sphere_contacts([0.; 3], f32::NAN, None).is_err());
        let material = RigidBoxMaterial::default();
        for id in [3, 1, 2] {
            world
                .insert(id, body([0.; 3], [1.; 3]), true, material)
                .unwrap();
        }
        let hit = world
            .raycast([3., 0., 0.], [-1., 0., 0.], 5., None)
            .unwrap()
            .unwrap();
        assert_eq!(hit.body, 1);
        assert!((hit.hit.distance - 2.).abs() < 1e-5);
        assert_eq!(
            world
                .raycast([3., 0., 0.], [-1., 0., 0.], 5., Some(1))
                .unwrap()
                .unwrap()
                .body,
            2
        );
        let ids: Vec<_> = world
            .sphere_contacts([1.5, 0., 0.], 0.6, Some(2))
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn failed_late_substep_preserves_entire_world() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        let mut moving = body([999_999., 0., 0.], [1.; 3]);
        moving.set_velocity([100., 0., 0.]).unwrap();
        world
            .insert(1, moving, false, RigidBoxMaterial::default())
            .unwrap();
        let before = world.body(1).unwrap().clone();
        assert!(world.step(0.1).is_err());
        assert_eq!(world.body(1).unwrap(), &before);
    }

    #[test]
    #[ignore = "manual release-mode benchmark"]
    fn rigid_world_benchmark() {
        let mut world = RigidBoxWorld::default();
        world.set_gravity([0.; 3]).unwrap();
        for id in 1..=128 {
            world
                .insert(
                    id,
                    body([id as f32 * 3., 0., 0.], [1.; 3]),
                    false,
                    RigidBoxMaterial::default(),
                )
                .unwrap();
        }
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            world.step(1. / 120.).unwrap();
        }
        eprintln!(
            "128 separated rigid boxes, 1000 steps: {:?}",
            start.elapsed()
        );
        let mut contacts = RigidBoxWorld::default();
        contacts.set_gravity([0.; 3]).unwrap();
        for pair in 0..32 {
            for side in 0..2 {
                contacts
                    .insert(
                        pair * 2 + side + 1,
                        body([pair as f32 * 5. + side as f32 * 1.99, 0., 0.], [1.; 3]),
                        false,
                        RigidBoxMaterial::default(),
                    )
                    .unwrap();
            }
        }
        let start = std::time::Instant::now();
        for _ in 0..200 {
            contacts.step(1. / 120.).unwrap();
        }
        eprintln!(
            "64 rigid boxes in 32 touching pairs, 200 steps: {:?}",
            start.elapsed()
        );
    }
}
