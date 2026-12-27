use crate::{CollisionWorld, MeshCollision, TerrainCollision};
use gana_core::BoxCollisionFilter;
pub use gana_core::Buoyancy;
use std::collections::BTreeMap;

type V = [f32; 3];
pub(crate) type MotionSegment = (V, V);
pub(crate) type BodyPaths = BTreeMap<u64, Vec<MotionSegment>>;

// Missing records use the same all-groups default as authored rigid previews.
fn pair_allowed(filters: &BTreeMap<u64, BoxCollisionFilter>, a: u64, b: u64) -> bool {
    if filters.is_empty() {
        return true;
    }
    let (am, ax) = filters
        .get(&a)
        .map_or((u32::MAX, u32::MAX), |f| (f.membership, f.mask));
    let (bm, bx) = filters
        .get(&b)
        .map_or((u32::MAX, u32::MAX), |f| (f.membership, f.mask));
    am & bx != 0 && bm & ax != 0
}

// Filter only box pairs. Terrain and mesh surfaces retain their existing behavior.
struct StaticQueries<'a> {
    world: &'a CollisionWorld,
    filters: &'a BTreeMap<u64, BoxCollisionFilter>,
}

impl StaticQueries<'_> {
    fn cast(
        &self,
        body: &DynamicBox,
        direction: V,
        distance: f32,
    ) -> Result<Option<crate::BoxCastHit>, String> {
        if self.filters.is_empty() {
            return self.world.cast_box(
                body.position,
                body.half_extents,
                direction,
                distance,
                false,
                None,
            );
        }
        Ok(self
            .world
            .cast_box_all(
                body.position,
                body.half_extents,
                direction,
                distance,
                false,
                None,
            )?
            .into_iter()
            .find(|hit| pair_allowed(self.filters, body.id, hit.object)))
    }

    fn overlap(&self, body: &DynamicBox) -> Result<Option<crate::BoxOverlap>, String> {
        if self.filters.is_empty() {
            return self
                .world
                .overlap_box(body.position, body.half_extents, None);
        }
        Ok(self
            .world
            .overlap_box_all(body.position, body.half_extents, None)?
            .into_iter()
            .find(|hit| pair_allowed(self.filters, body.id, hit.object)))
    }
}

fn record_motion(paths: Option<&mut BodyPaths>, body: &DynamicBox, old: V) {
    if old != body.position {
        if let Some(paths) = paths {
            paths.entry(body.id).or_default().push((old, body.position));
        }
    }
}

fn dot(a: V, b: V) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn add_scaled(a: V, b: V, scale: f32) -> V {
    std::array::from_fn(|i| a[i] + b[i] * scale)
}

fn static_contact(body: &mut DynamicBox, normal: V) {
    let inward = dot(body.velocity, normal).min(0.);
    let impulse = -(1. + body.restitution) * inward;
    body.velocity = add_scaled(body.velocity, normal, impulse);
    let tangent = add_scaled(body.velocity, normal, -dot(body.velocity, normal));
    let speed = dot(tangent, tangent).sqrt();
    if speed > 1e-6 {
        body.velocity = add_scaled(
            body.velocity,
            tangent,
            -(body.friction * impulse / speed).min(1.),
        );
    }
}

fn cast_static(
    body: &DynamicBox,
    direction: V,
    distance: f32,
    world: &StaticQueries<'_>,
    terrain: Option<&TerrainCollision>,
    meshes: Option<&MeshCollision>,
) -> Result<Option<crate::BoxCastHit>, String> {
    let mut hit = world.cast(body, direction, distance)?;
    for candidate in [
        terrain
            .map(|t| t.cast_box(body.position, body.half_extents, direction, distance, None))
            .transpose()?
            .flatten(),
        meshes
            .map(|m| m.cast_box(body.position, body.half_extents, direction, distance, None))
            .transpose()?
            .flatten(),
    ]
    .into_iter()
    .flatten()
    {
        if hit.is_none_or(|h| (candidate.distance, candidate.object) < (h.distance, h.object)) {
            hit = Some(candidate);
        }
    }
    Ok(hit)
}

// Constraint corrections must also respect static surfaces, including thin meshes.
fn translate_static(
    body: &mut DynamicBox,
    delta: V,
    world: &StaticQueries<'_>,
    terrain: Option<&TerrainCollision>,
    meshes: Option<&MeshCollision>,
) -> Result<(), String> {
    let distance = dot(delta, delta).sqrt();
    if distance < 1e-6 {
        return Ok(());
    }
    let direction = delta.map(|v| v / distance);
    if let Some(hit) = cast_static(body, direction, distance, world, terrain, meshes)? {
        body.position = add_scaled(body.position, direction, (hit.distance - 0.001).max(0.));
        static_contact(body, hit.normal);
    } else {
        body.position = add_scaled(body.position, direction, distance);
    }
    Ok(())
}

fn recover_static(
    body: &mut DynamicBox,
    world: &StaticQueries<'_>,
    terrain: Option<&TerrainCollision>,
    meshes: Option<&MeshCollision>,
) -> Result<(), String> {
    // Bound correction distance and iteration count for invalid or conflicting geometry.
    for _ in 0..4 {
        let mut hit = world.overlap(body)?;
        for candidate in [
            terrain
                .map(|t| t.overlap_box(body.position, body.half_extents, None))
                .transpose()?
                .flatten(),
            meshes
                .map(|m| m.overlap_box(body.position, body.half_extents, None))
                .transpose()?
                .flatten(),
        ]
        .into_iter()
        .flatten()
        {
            if hit.is_none_or(|h| {
                candidate.depth > h.depth
                    || (candidate.depth == h.depth && candidate.object < h.object)
            }) {
                hit = Some(candidate);
            }
        }
        let Some(hit) = hit.filter(|h| h.depth > 0.0001) else {
            break;
        };
        body.position = add_scaled(body.position, hit.normal, (hit.depth + 0.001).min(1.));
        static_contact(body, hit.normal);
    }
    Ok(())
}

/// A translating world-axis-aligned box. Position is its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicBox {
    pub id: u64,
    pub position: V,
    pub velocity: V,
    pub half_extents: V,
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
}

/// First contact between two translating, axis-aligned boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicBoxHit {
    /// Seconds from the start of the supplied interval.
    pub time: f32,
    /// Contact normal pointing from the second box toward the first.
    pub normal: V,
}

fn sweep_pair(a: &DynamicBox, b: &DynamicBox, duration: f32) -> Option<DynamicBoxHit> {
    let mut enter = f32::NEG_INFINITY;
    let mut exit = f32::INFINITY;
    let mut normal = [0.; 3];
    for axis in 0..3 {
        let offset = a.position[axis] - b.position[axis];
        let speed = a.velocity[axis] - b.velocity[axis];
        let extent = a.half_extents[axis] + b.half_extents[axis];
        if speed.abs() < 1e-8 {
            // Sliding along a touching face does not create an impact.
            if offset.abs() >= extent {
                return None;
            }
            continue;
        }
        let t0 = (-extent - offset) / speed;
        let t1 = (extent - offset) / speed;
        let near = t0.min(t1);
        let far = t0.max(t1);
        if near > enter {
            enter = near;
            normal = [0.; 3];
            normal[axis] = -speed.signum();
        }
        exit = exit.min(far);
        if enter > exit {
            return None;
        }
    }
    // Existing penetrations are handled by the overlap solver.
    if enter < 0. || enter > duration || exit <= enter {
        return None;
    }
    Some(DynamicBoxHit {
        time: enter,
        normal,
    })
}

/// A fixed distance between the centers of two dynamic boxes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceJoint {
    pub a: u64,
    pub b: u64,
    pub distance: f32,
}

/// Read-only distance constraint error in the current simulation state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceJointDiagnostic {
    pub joint: DistanceJoint,
    pub current_distance: f32,
    /// Current distance minus the requested distance.
    pub error: f32,
    /// Relative speed along the axis, absent when centers coincide.
    pub axial_speed: Option<f32>,
}

/// A center-to-center constraint that permits motion within a distance interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceLimitJoint {
    pub a: u64,
    pub b: u64,
    pub min_distance: f32,
    pub max_distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceLimitDiagnostic {
    pub joint: DistanceLimitJoint,
    pub current_distance: f32,
    /// Signed distance outside the permitted interval, zero inside it.
    pub error: f32,
    pub axial_speed: Option<f32>,
}

impl DynamicBox {
    /// Sweep two boxes at constant velocity. Initial overlaps are excluded.
    pub fn sweep_against(
        &self,
        other: &Self,
        duration: f32,
    ) -> Result<Option<DynamicBoxHit>, String> {
        self.validate()?;
        other.validate()?;
        if self.id == other.id || !(0. ..=1000.).contains(&duration) {
            return Err("Invalid dynamic box sweep".into());
        }
        Ok(sweep_pair(self, other, duration))
    }

    fn validate(&self) -> Result<(), String> {
        if self.id == 0
            || self
                .position
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e6)
            || self
                .velocity
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e4)
            || self
                .half_extents
                .iter()
                .any(|v| !(0.001..=1000.).contains(v))
            || !(0.001..=1e6).contains(&self.mass)
            || !(0. ..=1.).contains(&self.restitution)
            || !(0. ..=2.).contains(&self.friction)
        {
            return Err("Invalid dynamic box".into());
        }
        Ok(())
    }
}

fn solve_overlapping_pair(
    bodies: &mut [DynamicBox],
    i: usize,
    j: usize,
    static_world: &StaticQueries<'_>,
    terrain: Option<&TerrainCollision>,
    meshes: Option<&MeshCollision>,
    mut paths: Option<&mut BodyPaths>,
) -> Result<(), String> {
    let (left, right) = bodies.split_at_mut(j);
    let a = &mut left[i];
    let b = &mut right[0];
    let delta: V = std::array::from_fn(|k| a.position[k] - b.position[k]);
    let depth: V = std::array::from_fn(|k| a.half_extents[k] + b.half_extents[k] - delta[k].abs());
    if depth.iter().any(|v| *v <= 0.) {
        return Ok(());
    }
    let axis = (0..3)
        .min_by(|&x, &y| depth[x].total_cmp(&depth[y]))
        .unwrap();
    let mut normal = [0.; 3];
    normal[axis] = if delta[axis] < 0. { -1. } else { 1. };
    let ia = 1. / a.mass;
    let ib = 1. / b.mass;
    let correction = (depth[axis] - 0.0001).max(0.) / (ia + ib);
    let old = a.position;
    translate_static(
        a,
        normal.map(|v| v * correction * ia),
        static_world,
        terrain,
        meshes,
    )?;
    record_motion(paths.as_deref_mut(), a, old);
    let old = b.position;
    translate_static(
        b,
        normal.map(|v| -v * correction * ib),
        static_world,
        terrain,
        meshes,
    )?;
    record_motion(paths, b, old);
    pair_contact(a, b, normal);
    Ok(())
}

fn overlapping_pairs(bodies: &[DynamicBox]) -> Vec<(usize, usize)> {
    let mut order: Vec<_> = (0..bodies.len()).collect();
    order.sort_unstable_by(|&a, &b| {
        (bodies[a].position[0] - bodies[a].half_extents[0])
            .total_cmp(&(bodies[b].position[0] - bodies[b].half_extents[0]))
            .then(a.cmp(&b))
    });
    let mut pairs = Vec::new();
    for (n, &a) in order.iter().enumerate() {
        let max_x = bodies[a].position[0] + bodies[a].half_extents[0];
        for &b in &order[n + 1..] {
            if bodies[b].position[0] - bodies[b].half_extents[0] >= max_x {
                break;
            }
            if (1..3).all(|k| {
                (bodies[a].position[k] - bodies[b].position[k]).abs()
                    < bodies[a].half_extents[k] + bodies[b].half_extents[k]
            }) {
                pairs.push((a.min(b), a.max(b)));
            }
        }
    }
    pairs.sort_unstable();
    pairs
}

// Resolve a contact impulse without changing either center.
fn pair_contact(a: &mut DynamicBox, b: &mut DynamicBox, normal: V) {
    let ia = 1. / a.mass;
    let ib = 1. / b.mass;
    let relative: V = std::array::from_fn(|k| a.velocity[k] - b.velocity[k]);
    let inward = dot(relative, normal);
    if inward >= 0. {
        return;
    }
    let impulse = -(1. + a.restitution.min(b.restitution)) * inward / (ia + ib);
    a.velocity = add_scaled(a.velocity, normal, impulse * ia);
    b.velocity = add_scaled(b.velocity, normal, -impulse * ib);
    let tangent = add_scaled(relative, normal, -inward);
    let speed = dot(tangent, tangent).sqrt();
    if speed > 1e-6 {
        let friction = (a.friction.min(b.friction) * impulse).min(speed / (ia + ib));
        a.velocity = add_scaled(a.velocity, tangent, -friction * ia / speed);
        b.velocity = add_scaled(b.velocity, tangent, friction * ib / speed);
    }
}

#[derive(Clone, Copy)]
enum MotionImpact {
    Static(usize, V),
    Pair(usize, usize, V),
}

// All bodies advance on the same clock so a static impact can change subsequent pair times.
fn advance_continuous(
    bodies: &mut [DynamicBox],
    world: &StaticQueries<'_>,
    terrain: Option<&TerrainCollision>,
    meshes: Option<&MeshCollision>,
    dt: f32,
    mut paths: Option<&mut BodyPaths>,
) -> Result<(), String> {
    let mut remaining = dt;
    let limit = 64 + bodies.len() * 4;
    for _ in 0..limit {
        if remaining <= 0. {
            return Ok(());
        }
        let mut next: Option<(f32, MotionImpact)> = None;
        for (i, body) in bodies.iter().enumerate() {
            let speed = dot(body.velocity, body.velocity).sqrt();
            if speed < 1e-6 {
                continue;
            }
            let direction = body.velocity.map(|v| v / speed);
            if let Some(hit) =
                cast_static(body, direction, speed * remaining, world, terrain, meshes)?
            {
                if dot(body.velocity, hit.normal) < -1e-6 {
                    let time = ((hit.distance - 0.001).max(0.) / speed).min(remaining);
                    if next.is_none_or(|(t, _)| time < t) {
                        next = Some((time, MotionImpact::Static(i, hit.normal)));
                    }
                }
            }
        }
        // Sweep the X intervals over the remaining time before testing relative motion.
        let mut bounds: Vec<_> = bodies
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let end = b.position[0] + b.velocity[0] * remaining;
                (
                    i,
                    b.position[0].min(end) - b.half_extents[0],
                    b.position[0].max(end) + b.half_extents[0],
                )
            })
            .collect();
        bounds.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        for (n, &(a, _, max)) in bounds.iter().enumerate() {
            for &(b, min, _) in &bounds[n + 1..] {
                if min > max {
                    break;
                }
                let (i, j) = (a.min(b), a.max(b));
                if !pair_allowed(world.filters, bodies[i].id, bodies[j].id) {
                    continue;
                }
                if let Some(hit) = sweep_pair(&bodies[i], &bodies[j], remaining) {
                    if next.is_none_or(|(t, _)| hit.time < t) {
                        next = Some((hit.time, MotionImpact::Pair(i, j, hit.normal)));
                    }
                }
            }
        }
        let time = next.map_or(remaining, |(t, _)| t);
        for body in bodies.iter_mut() {
            let old = body.position;
            body.position = add_scaled(body.position, body.velocity, time);
            record_motion(paths.as_deref_mut(), body, old);
        }
        remaining = (remaining - time).max(0.);
        match next {
            None => return Ok(()),
            Some((_, MotionImpact::Static(i, normal))) => static_contact(&mut bodies[i], normal),
            Some((_, MotionImpact::Pair(i, j, normal))) => {
                let (left, right) = bodies.split_at_mut(j);
                pair_contact(&mut left[i], &mut right[0], normal);
            }
        }
    }
    Err("Continuous box impact budget exhausted".into())
}

/// Small translational box solver. Static geometry is supplied separately.
/// Dynamic pairs are discrete by default. Optional continuous impacts prevent linear tunneling.
#[derive(Clone, Debug)]
pub struct BoxDynamics {
    bodies: BTreeMap<u64, DynamicBox>,
    filters: BTreeMap<u64, BoxCollisionFilter>,
    distance_anchors: BTreeMap<u64, V>,
    joints: BTreeMap<(u64, u64), DistanceJoint>,
    limit_joints: BTreeMap<(u64, u64), DistanceLimitJoint>,
    gravity: V,
    buoyancy: BTreeMap<u64, Buoyancy>,
    continuous_pairs: bool,
    solver_iterations: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct StreamedBodyState {
    pub body: DynamicBox,
    pub buoyancy: Option<Buoyancy>,
}

impl Default for BoxDynamics {
    fn default() -> Self {
        Self {
            bodies: BTreeMap::new(),
            filters: BTreeMap::new(),
            distance_anchors: BTreeMap::new(),
            joints: BTreeMap::new(),
            limit_joints: BTreeMap::new(),
            gravity: [0., -20., 0.],
            buoyancy: BTreeMap::new(),
            continuous_pairs: false,
            solver_iterations: 4,
        }
    }
}

pub(crate) const MAX_STREAMED_BODIES: usize = 4096;

impl BoxDynamics {
    pub(crate) fn encode_streamed_checkpoint(
        &self,
        states: &BTreeMap<u64, StreamedBodyState>,
    ) -> Result<String, String> {
        use std::fmt::Write;
        if states.len() > MAX_STREAMED_BODIES {
            return Err("Too many streamed body states".into());
        }
        let [x, y, z] = self.gravity;
        let mut out = format!(
            "gana-streamed-physics 1\nsettings {:08x} {:08x} {:08x} {} {}\n",
            x.to_bits(),
            y.to_bits(),
            z.to_bits(),
            self.solver_iterations,
            u8::from(self.continuous_pairs)
        );
        for (&id, state) in states {
            state.body.validate()?;
            if id != state.body.id {
                return Err("Invalid streamed body identity".into());
            }
            write!(&mut out, "body {id}").map_err(|e| e.to_string())?;
            for value in state
                .body
                .position
                .iter()
                .chain(&state.body.velocity)
                .chain(&state.body.half_extents)
                .chain([
                    &state.body.mass,
                    &state.body.restitution,
                    &state.body.friction,
                ])
            {
                write!(&mut out, " {:08x}", value.to_bits()).map_err(|e| e.to_string())?;
            }
            if let Some(buoyancy) = state.buoyancy {
                buoyancy.validate()?;
                writeln!(
                    &mut out,
                    " {:08x} {:08x}",
                    buoyancy.density_ratio.to_bits(),
                    buoyancy.drag.to_bits()
                )
                .map_err(|e| e.to_string())?;
            } else {
                out.push_str(" -\n");
            }
        }
        Ok(out)
    }

    pub(crate) fn decode_streamed_checkpoint(
        text: &str,
    ) -> Result<(Self, BTreeMap<u64, StreamedBodyState>), String> {
        if text.len() > 2 * 1024 * 1024 {
            return Err("Streamed physics checkpoint is too large".into());
        }
        fn number(s: &str) -> Result<f32, String> {
            if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid streamed physics number".into());
            }
            let value = f32::from_bits(
                u32::from_str_radix(s, 16).map_err(|_| "Invalid streamed physics number")?,
            );
            if !value.is_finite() {
                return Err("Invalid streamed physics number".into());
            }
            Ok(value)
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-streamed-physics 1") {
            return Err("Invalid streamed physics checkpoint".into());
        }
        let settings: Vec<_> = lines
            .next()
            .ok_or("Missing streamed physics settings")?
            .split_whitespace()
            .collect();
        let ["settings", x, y, z, iterations, continuous] = settings.as_slice() else {
            return Err("Invalid streamed physics settings".into());
        };
        let mut solver = Self::default();
        solver.set_gravity([number(x)?, number(y)?, number(z)?])?;
        solver.set_solver_iterations(
            iterations
                .parse()
                .map_err(|_| "Invalid streamed solver iterations")?,
        )?;
        solver.continuous_pairs = match *continuous {
            "0" => false,
            "1" => true,
            _ => return Err("Invalid streamed physics setting".into()),
        };
        let mut states = BTreeMap::new();
        for line in lines {
            if states.len() >= MAX_STREAMED_BODIES {
                return Err("Too many streamed body states".into());
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 15 || fields[0] != "body" {
                return Err("Invalid streamed body record".into());
            }
            let id = fields[1]
                .parse::<u64>()
                .map_err(|_| "Invalid streamed body ID")?;
            let mut values = [0.; 12];
            for (value, field) in values.iter_mut().zip(&fields[2..14]) {
                *value = number(field)?;
            }
            let body = DynamicBox {
                id,
                position: values[0..3].try_into().unwrap(),
                velocity: values[3..6].try_into().unwrap(),
                half_extents: values[6..9].try_into().unwrap(),
                mass: values[9],
                restitution: values[10],
                friction: values[11],
            };
            body.validate()?;
            let buoyancy = match &fields[14..] {
                ["-"] => None,
                [density, drag] => {
                    let b = Buoyancy {
                        density_ratio: number(density)?,
                        drag: number(drag)?,
                    };
                    b.validate()?;
                    Some(b)
                }
                _ => return Err("Invalid streamed buoyancy record".into()),
            };
            if states
                .insert(id, StreamedBodyState { body, buoyancy })
                .is_some()
            {
                return Err("Duplicate streamed body ID".into());
            }
        }
        Ok((solver, states))
    }

    pub(crate) fn streamed_state(&self, id: u64) -> Option<StreamedBodyState> {
        Some(StreamedBodyState {
            body: *self.bodies.get(&id)?,
            buoyancy: self.buoyancy.get(&id).copied(),
        })
    }

    pub(crate) fn restore_streamed_state(
        &mut self,
        state: StreamedBodyState,
    ) -> Result<(), String> {
        state.body.validate()?;
        let current = self
            .bodies
            .get(&state.body.id)
            .ok_or("Missing streamed body")?;
        if current.half_extents != state.body.half_extents
            || current.mass != state.body.mass
            || current.restitution != state.body.restitution
            || current.friction != state.body.friction
        {
            return Err("Streamed body definition changed".into());
        }
        self.set_buoyancy(state.body.id, state.buoyancy)?;
        self.bodies.insert(state.body.id, state.body);
        Ok(())
    }

    pub(crate) fn copy_stream_settings(&mut self, previous: &Self) {
        self.gravity = previous.gravity;
        self.continuous_pairs = previous.continuous_pairs;
        self.solver_iterations = previous.solver_iterations;
    }

    pub(crate) fn validate_stream_constraints(
        &self,
        scene: &gana_core::Scene,
    ) -> Result<(), String> {
        if !self.joints.is_empty()
            || self.limit_joints.len() != scene.box_distance_limits.len()
            || scene.box_distance_limits.iter().any(|limit| {
                self.limit_joints
                    .get(&(limit.a.min(limit.b), limit.a.max(limit.b)))
                    .is_none_or(|joint| {
                        joint.min_distance != limit.min_distance
                            || joint.max_distance != limit.max_distance
                    })
            })
        {
            return Err(
                "Runtime constraint topology changes are unsupported during world streaming".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn encode_checkpoint(&self) -> String {
        use std::fmt::Write;
        let [x, y, z] = self.gravity;
        let mut out = format!(
            "gana-box-dynamics 1\nsettings {x} {y} {z} {} {}\n",
            self.solver_iterations,
            u8::from(self.continuous_pairs)
        );
        for body in self.bodies.values() {
            write!(&mut out, "body {}", body.id).unwrap();
            for value in body
                .position
                .iter()
                .chain(&body.velocity)
                .chain(&body.half_extents)
            {
                write!(&mut out, " {value}").unwrap();
            }
            writeln!(
                &mut out,
                " {} {} {}",
                body.mass, body.restitution, body.friction
            )
            .unwrap();
        }
        for (id, [x, y, z]) in &self.distance_anchors {
            writeln!(&mut out, "anchor {id} {x} {y} {z}").unwrap();
        }
        for joint in self.joints.values() {
            writeln!(&mut out, "joint {} {} {}", joint.a, joint.b, joint.distance).unwrap();
        }
        for joint in self.limit_joints.values() {
            writeln!(
                &mut out,
                "limit {} {} {} {}",
                joint.a, joint.b, joint.min_distance, joint.max_distance
            )
            .unwrap();
        }
        for (id, settings) in &self.buoyancy {
            writeln!(
                &mut out,
                "buoyancy {id} {} {}",
                settings.density_ratio, settings.drag
            )
            .unwrap();
        }
        out
    }

    /// Decode into a new solver, retaining the current scene's body topology.
    pub(crate) fn decode_checkpoint(&self, text: &str) -> Result<Self, String> {
        if text.len() > 2 * 1024 * 1024 {
            return Err("Box dynamics checkpoint is too large".into());
        }
        fn number(s: &str) -> Result<f32, String> {
            s.parse::<f32>()
                .map_err(|_| "Invalid dynamics number".into())
        }
        fn id(s: &str) -> Result<u64, String> {
            s.parse().map_err(|_| "Invalid dynamics ID".into())
        }
        fn vector(s: &[&str]) -> Result<V, String> {
            Ok([number(s[0])?, number(s[1])?, number(s[2])?])
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-box-dynamics 1") {
            return Err("Unsupported box dynamics checkpoint".into());
        }
        let settings: Vec<_> = lines
            .next()
            .ok_or("Missing dynamics settings")?
            .split_whitespace()
            .collect();
        let ["settings", x, y, z, iterations, continuous] = settings.as_slice() else {
            return Err("Invalid dynamics settings".into());
        };
        let mut next = Self::default();
        next.set_gravity(vector(&[x, y, z])?)?;
        next.set_solver_iterations(
            iterations
                .parse()
                .map_err(|_| "Invalid solver iterations")?,
        )?;
        next.continuous_pairs = match *continuous {
            "0" => false,
            "1" => true,
            _ => return Err("Invalid continuous setting".into()),
        };
        let mut buoyancy_ids = std::collections::BTreeSet::new();
        for (index, line) in lines.enumerate() {
            if index >= 5120 {
                return Err("Too many dynamics records".into());
            }
            let fields: Vec<_> = line.split_whitespace().collect();
            match fields.as_slice() {
                ["body", body_id, values @ ..] if values.len() == 12 => {
                    next.insert(DynamicBox {
                        id: id(body_id)?,
                        position: vector(&values[0..3])?,
                        velocity: vector(&values[3..6])?,
                        half_extents: vector(&values[6..9])?,
                        mass: number(values[9])?,
                        restitution: number(values[10])?,
                        friction: number(values[11])?,
                    })?;
                }
                ["anchor", anchor, x, y, z] => {
                    next.insert_distance_anchor(id(anchor)?, vector(&[x, y, z])?)?
                }
                ["joint", a, b, distance] => next.add_distance_joint(DistanceJoint {
                    a: id(a)?,
                    b: id(b)?,
                    distance: number(distance)?,
                })?,
                ["limit", a, b, min, max] => next.add_distance_limit(DistanceLimitJoint {
                    a: id(a)?,
                    b: id(b)?,
                    min_distance: number(min)?,
                    max_distance: number(max)?,
                })?,
                ["buoyancy", body, density, drag] => {
                    let body = id(body)?;
                    if !buoyancy_ids.insert(body) {
                        return Err("Duplicate buoyancy record".into());
                    }
                    next.set_buoyancy(
                        body,
                        Some(Buoyancy {
                            density_ratio: number(density)?,
                            drag: number(drag)?,
                        }),
                    )?;
                }
                _ => return Err("Invalid dynamics record".into()),
            }
        }
        next.filters = self.filters.clone();
        if next.bodies.len() != self.bodies.len()
            || next.bodies.iter().any(|(id, body)| {
                self.bodies.get(id).is_none_or(|original| {
                    original.half_extents != body.half_extents
                        || original.mass != body.mass
                        || original.restitution != body.restitution
                        || original.friction != body.friction
                })
            })
        {
            return Err("Dynamic body configuration differs".into());
        }
        Ok(next)
    }

    pub(crate) fn distance_anchors(&self) -> impl Iterator<Item = (u64, V)> + '_ {
        self.distance_anchors
            .iter()
            .map(|(&id, &position)| (id, position))
    }

    /// Set the number of pair and distance-constraint correction passes per step.
    /// Higher values can improve chains at additional collision-query cost.
    pub fn set_solver_iterations(&mut self, iterations: u8) -> Result<(), String> {
        if !(1..=32).contains(&iterations) {
            return Err("Invalid box solver iteration count".into());
        }
        self.solver_iterations = iterations;
        Ok(())
    }

    pub fn solver_iterations(&self) -> u8 {
        self.solver_iterations
    }

    /// Shift body centers together. Velocities, joints and buoyancy settings
    /// are frame-independent and remain unchanged.
    pub fn shift_origin(&mut self, delta: V) -> Result<(), String> {
        if !delta.iter().all(|v| v.is_finite()) {
            return Err("Invalid dynamic origin shift".into());
        }
        let mut bodies = self.bodies.clone();
        for body in bodies.values_mut() {
            body.position = crate::spatial_origin::shifted_position(body.position, delta)?;
            body.validate()?;
        }
        let mut anchors = self.distance_anchors.clone();
        for position in anchors.values_mut() {
            *position = crate::spatial_origin::shifted_position(*position, delta)?;
            if position.iter().any(|v| v.abs() > 1e6) {
                return Err("Distance anchor exceeds local coordinate limits".into());
            }
        }
        self.bodies = bodies;
        self.distance_anchors = anchors;
        Ok(())
    }

    /// Whether continuous impacts between translating boxes are enabled.
    pub fn continuous_pairs_enabled(&self) -> bool {
        self.continuous_pairs
    }

    /// Enable continuous impacts between translating boxes. The default uses discrete pairs.
    /// A step fails atomically if the bounded impact budget is exhausted.
    pub fn set_continuous_pairs(&mut self, enabled: bool) {
        self.continuous_pairs = enabled;
    }

    pub fn set_gravity(&mut self, gravity: V) -> Result<(), String> {
        if gravity.iter().any(|v| !v.is_finite() || v.abs() > 1000.) {
            return Err("Invalid gravity".into());
        }
        self.gravity = gravity;
        Ok(())
    }

    /// Set authored pair filters for dynamic and static box IDs.
    /// IDs not listed accept all groups. Explicit spatial queries remain unfiltered.
    pub fn set_collision_filters(&mut self, filters: &[BoxCollisionFilter]) -> Result<(), String> {
        if filters.len() > 4096 {
            return Err("Too many box collision filters".into());
        }
        let mut next = BTreeMap::new();
        for &filter in filters {
            if filter.object == 0 || next.insert(filter.object, filter).is_some() {
                return Err("Invalid or duplicate box collision filter".into());
            }
        }
        self.filters = next;
        Ok(())
    }

    pub fn insert(&mut self, body: DynamicBox) -> Result<(), String> {
        body.validate()?;
        if self.bodies.len() >= 1024
            || self.bodies.contains_key(&body.id)
            || self.distance_anchors.contains_key(&body.id)
        {
            return Err("Dynamic box limit reached or duplicate ID".into());
        }
        self.bodies.insert(body.id, body);
        Ok(())
    }

    pub fn set_buoyancy(&mut self, id: u64, settings: Option<Buoyancy>) -> Result<(), String> {
        if !self.bodies.contains_key(&id) {
            return Err("Unknown dynamic box".into());
        }
        if let Some(settings) = settings {
            settings.validate()?;
            self.buoyancy.insert(id, settings);
        } else {
            self.buoyancy.remove(&id);
        }
        Ok(())
    }

    pub(crate) fn has_buoyancy(&self) -> bool {
        !self.buoyancy.is_empty()
    }

    /// Replace the velocity of a dynamic box after validating the complete body.
    pub fn set_velocity(&mut self, id: u64, velocity: V) -> Result<(), String> {
        let mut body = *self.bodies.get(&id).ok_or("Unknown dynamic box")?;
        body.velocity = velocity;
        body.validate()?;
        self.bodies.insert(id, body);
        Ok(())
    }

    /// Apply an instantaneous linear impulse in world coordinates.
    pub fn apply_impulse(&mut self, id: u64, impulse: V) -> Result<(), String> {
        let body = self.bodies.get(&id).ok_or("Unknown dynamic box")?;
        if impulse.iter().any(|v| !v.is_finite()) {
            return Err("Invalid box impulse".into());
        }
        let velocity = add_scaled(body.velocity, impulse, 1. / body.mass);
        self.set_velocity(id, velocity)
    }

    pub fn body(&self, id: u64) -> Option<&DynamicBox> {
        self.bodies.get(&id)
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = &DynamicBox> {
        self.bodies.values()
    }

    pub fn remove(&mut self, id: u64) -> Option<DynamicBox> {
        self.joints.retain(|&(a, b), _| a != id && b != id);
        self.limit_joints.retain(|&(a, b), _| a != id && b != id);
        self.buoyancy.remove(&id);
        self.bodies.remove(&id)
    }

    /// Register a stationary world-space center for a distance limit.
    /// Collision geometry remains the caller's responsibility.
    pub fn insert_distance_anchor(&mut self, id: u64, position: V) -> Result<(), String> {
        if id == 0
            || self.bodies.contains_key(&id)
            || self.distance_anchors.contains_key(&id)
            || self.distance_anchors.len() >= 1024
            || position.iter().any(|v| !v.is_finite() || v.abs() > 1e6)
        {
            return Err("Invalid distance anchor".into());
        }
        self.distance_anchors.insert(id, position);
        Ok(())
    }

    /// Remove a stationary anchor and the limits that reference it.
    pub fn remove_distance_anchor(&mut self, id: u64) -> Option<V> {
        let position = self.distance_anchors.remove(&id)?;
        self.limit_joints.retain(|&(a, b), _| a != id && b != id);
        Some(position)
    }

    pub(crate) fn has_distance_anchor(&self, id: u64) -> bool {
        self.distance_anchors.contains_key(&id)
    }

    pub(crate) fn prune_distance_anchors(&mut self) {
        self.distance_anchors
            .retain(|&id, _| self.limit_joints.keys().any(|&(a, b)| a == id || b == id));
    }

    pub fn add_distance_joint(&mut self, mut joint: DistanceJoint) -> Result<(), String> {
        if joint.a == joint.b
            || !self.bodies.contains_key(&joint.a)
            || !self.bodies.contains_key(&joint.b)
            || !(0.001..=1e6).contains(&joint.distance)
            || self.joints.len() + self.limit_joints.len() >= 1024
        {
            return Err("Invalid distance joint".into());
        }
        if joint.a > joint.b {
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        let key = (joint.a, joint.b);
        if self.joints.contains_key(&key) || self.limit_joints.contains_key(&key) {
            return Err("Duplicate distance joint".into());
        }
        self.joints.insert(key, joint);
        Ok(())
    }

    pub fn remove_distance_joint(&mut self, a: u64, b: u64) -> Option<DistanceJoint> {
        self.joints.remove(&(a.min(b), a.max(b)))
    }

    /// Add a unilateral distance interval. A body pair may have one constraint.
    pub fn add_distance_limit(&mut self, mut joint: DistanceLimitJoint) -> Result<(), String> {
        let known = |id| self.bodies.contains_key(&id) || self.distance_anchors.contains_key(&id);
        if joint.a == joint.b
            || !known(joint.a)
            || !known(joint.b)
            || (!self.bodies.contains_key(&joint.a) && !self.bodies.contains_key(&joint.b))
            || !(0.001..=1e6).contains(&joint.min_distance)
            || !(joint.min_distance..=1e6).contains(&joint.max_distance)
            || self.joints.len() + self.limit_joints.len() >= 1024
        {
            return Err("Invalid distance limit".into());
        }
        if joint.a > joint.b {
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        let key = (joint.a, joint.b);
        if self.joints.contains_key(&key) || self.limit_joints.contains_key(&key) {
            return Err("Duplicate distance constraint".into());
        }
        self.limit_joints.insert(key, joint);
        Ok(())
    }

    pub fn remove_distance_limit(&mut self, a: u64, b: u64) -> Option<DistanceLimitJoint> {
        self.limit_joints.remove(&(a.min(b), a.max(b)))
    }

    pub fn distance_limit_diagnostics(&self) -> Vec<DistanceLimitDiagnostic> {
        self.limit_joints
            .values()
            .map(|&joint| {
                let state = |id| {
                    self.bodies.get(&id).map_or_else(
                        || (self.distance_anchors[&id], [0.; 3]),
                        |body| (body.position, body.velocity),
                    )
                };
                let (a_position, a_velocity) = state(joint.a);
                let (b_position, b_velocity) = state(joint.b);
                let delta = std::array::from_fn(|i| a_position[i] - b_position[i]);
                let distance = dot(delta, delta).sqrt();
                let relative = std::array::from_fn(|i| a_velocity[i] - b_velocity[i]);
                DistanceLimitDiagnostic {
                    joint,
                    current_distance: distance,
                    error: distance - distance.clamp(joint.min_distance, joint.max_distance),
                    axial_speed: (distance > 1e-6).then(|| dot(relative, delta) / distance),
                }
            })
            .collect()
    }

    /// Inspect distance joints in canonical body-ID order without solving them.
    pub fn distance_joint_diagnostics(&self) -> Vec<DistanceJointDiagnostic> {
        self.joints
            .values()
            .map(|&joint| {
                let a = &self.bodies[&joint.a];
                let b = &self.bodies[&joint.b];
                let delta = std::array::from_fn(|i| a.position[i] - b.position[i]);
                let distance = dot(delta, delta).sqrt();
                let axial_speed = if distance > 1e-6 {
                    let relative = std::array::from_fn(|i| a.velocity[i] - b.velocity[i]);
                    Some(dot(relative, delta) / distance)
                } else {
                    None
                };
                DistanceJointDiagnostic {
                    joint,
                    current_distance: distance,
                    error: distance - joint.distance,
                    axial_speed,
                }
            })
            .collect()
    }

    /// Advance atomically. Static colliders must exclude the dynamic bodies.
    pub fn step(&mut self, static_world: &CollisionWorld, dt: f32) -> Result<(), String> {
        self.step_internal(static_world, None, None, dt, None, None)
    }

    /// Include cached heightfield surfaces in the contact approximation.
    pub fn step_with_terrain(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), None, dt, None, None)
    }

    /// Sample water at the bottom center of each buoyant box before integration.
    pub fn step_with_water(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
        water: &dyn Fn(V) -> Result<Option<gana_core::WaterHit>, String>,
    ) -> Result<(), String> {
        self.step_internal(
            static_world,
            Some(terrain),
            None,
            dt,
            Some(&|bottom, top| {
                let Some(hit) = water(bottom)? else {
                    return Ok(0.);
                };
                if !hit.surface.iter().all(|v| v.is_finite()) {
                    return Err("Invalid water surface".into());
                }
                Ok(((hit.surface[1] - bottom[1]) / (top[1] - bottom[1])).clamp(0., 1.))
            }),
            None,
        )
    }

    /// Sample the fraction of each box's vertical center segment in water.
    pub fn step_with_water_segments(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        dt: f32,
        water: &dyn Fn(V, V) -> Result<f32, String>,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), None, dt, Some(water), None)
    }

    /// Advance against the complete static scene and optional water sampling.
    pub fn step_with_scene(
        &mut self,
        static_world: &CollisionWorld,
        terrain: &TerrainCollision,
        meshes: &MeshCollision,
        dt: f32,
        water: Option<&dyn Fn(V, V) -> Result<f32, String>>,
    ) -> Result<(), String> {
        self.step_internal(static_world, Some(terrain), Some(meshes), dt, water, None)
    }

    pub(crate) fn step_with_scene_traced(
        &mut self,
        world: &CollisionWorld,
        terrain: &TerrainCollision,
        meshes: &MeshCollision,
        dt: f32,
        water: Option<&dyn Fn(V, V) -> Result<f32, String>>,
    ) -> Result<BodyPaths, String> {
        let mut paths = BodyPaths::new();
        self.step_internal(
            world,
            Some(terrain),
            Some(meshes),
            dt,
            water,
            Some(&mut paths),
        )?;
        Ok(paths)
    }

    fn step_internal(
        &mut self,
        static_world: &CollisionWorld,
        terrain: Option<&TerrainCollision>,
        meshes: Option<&MeshCollision>,
        dt: f32,
        water: Option<&dyn Fn(V, V) -> Result<f32, String>>,
        mut paths: Option<&mut BodyPaths>,
    ) -> Result<(), String> {
        if !(0.00001..=0.1).contains(&dt) {
            return Err("Invalid dynamics step".into());
        }
        let static_queries = StaticQueries {
            world: static_world,
            filters: &self.filters,
        };
        let mut bodies: Vec<_> = self.bodies.values().copied().collect();
        for body in &mut bodies {
            recover_static(body, &static_queries, terrain, meshes)?;
            if let (Some(settings), Some(water)) = (self.buoyancy.get(&body.id), water) {
                let mut bottom = body.position;
                bottom[1] -= body.half_extents[1];
                let mut top = body.position;
                top[1] += body.half_extents[1];
                let submerged = water(bottom, top)?;
                if !(0. ..=1.).contains(&submerged) {
                    return Err("Invalid submerged fraction".into());
                }
                body.velocity = add_scaled(
                    body.velocity,
                    self.gravity,
                    -settings.density_ratio * submerged * dt,
                );
                let damping = (-settings.drag * submerged * dt).exp();
                body.velocity = body.velocity.map(|v| v * damping);
            }
            body.velocity = add_scaled(body.velocity, self.gravity, dt);
            if self.continuous_pairs {
                continue;
            }
            let mut remaining = dt;
            for _ in 0..4 {
                let speed = dot(body.velocity, body.velocity).sqrt();
                if speed < 1e-6 || remaining <= 1e-6 {
                    break;
                }
                let direction = body.velocity.map(|v| v / speed);
                let distance = speed * remaining;
                let hit = cast_static(body, direction, distance, &static_queries, terrain, meshes)?;
                let old = body.position;
                let Some(hit) = hit else {
                    body.position = add_scaled(body.position, direction, distance);
                    record_motion(paths.as_deref_mut(), body, old);
                    break;
                };
                let travel = (hit.distance - 0.001).max(0.);
                body.position = add_scaled(body.position, direction, travel);
                record_motion(paths.as_deref_mut(), body, old);
                remaining = (remaining - travel / speed).max(0.);
                static_contact(body, hit.normal);
            }
        }
        if self.continuous_pairs {
            // Separate pre-existing overlaps before sweeping, without treating recovery as travel.
            for _ in 0..4 {
                let pairs = overlapping_pairs(&bodies);
                let pairs: Vec<_> = pairs
                    .into_iter()
                    .filter(|&(i, j)| pair_allowed(&self.filters, bodies[i].id, bodies[j].id))
                    .collect();
                if pairs.is_empty() {
                    break;
                }
                for (i, j) in pairs {
                    solve_overlapping_pair(
                        &mut bodies,
                        i,
                        j,
                        &static_queries,
                        terrain,
                        meshes,
                        None,
                    )?;
                }
            }
            advance_continuous(
                &mut bodies,
                &static_queries,
                terrain,
                meshes,
                dt,
                paths.as_deref_mut(),
            )?;
        }
        // Rebuild candidates after corrections, in stable body ID order.
        for _ in 0..self.solver_iterations {
            let pairs = overlapping_pairs(&bodies);
            let pairs: Vec<_> = pairs
                .into_iter()
                .filter(|&(i, j)| pair_allowed(&self.filters, bodies[i].id, bodies[j].id))
                .collect();
            for &(i, j) in &pairs {
                solve_overlapping_pair(
                    &mut bodies,
                    i,
                    j,
                    &static_queries,
                    terrain,
                    meshes,
                    paths.as_deref_mut(),
                )?;
            }
            let constraints = self
                .joints
                .values()
                .map(|j| (j.a, j.b, j.distance, j.distance, true))
                .chain(
                    self.limit_joints
                        .values()
                        .map(|j| (j.a, j.b, j.min_distance, j.max_distance, false)),
                );
            for (first, second, min, max, fixed) in constraints {
                let anchor = self
                    .distance_anchors
                    .get(&first)
                    .map(|&p| (second, p))
                    .or_else(|| self.distance_anchors.get(&second).map(|&p| (first, p)));
                if let Some((dynamic_id, anchor_position)) = anchor {
                    let index = bodies.binary_search_by_key(&dynamic_id, |b| b.id).unwrap();
                    let body = &mut bodies[index];
                    let delta: V = std::array::from_fn(|k| body.position[k] - anchor_position[k]);
                    let length = dot(delta, delta).sqrt();
                    let normal = if length > 1e-6 {
                        delta.map(|v| v / length)
                    } else {
                        [1., 0., 0.]
                    };
                    let correction = length - length.clamp(min, max);
                    if correction != 0. {
                        let old = body.position;
                        translate_static(
                            body,
                            normal.map(|v| -v * correction),
                            &static_queries,
                            terrain,
                            meshes,
                        )?;
                        record_motion(paths.as_deref_mut(), body, old);
                    }
                    let speed = dot(body.velocity, normal);
                    if fixed || (length <= min && speed < 0.) || (length >= max && speed > 0.) {
                        body.velocity = add_scaled(body.velocity, normal, -speed);
                    }
                    continue;
                }
                let i = bodies.binary_search_by_key(&first, |b| b.id).unwrap();
                let j = bodies.binary_search_by_key(&second, |b| b.id).unwrap();
                let (left, right) = bodies.split_at_mut(j);
                let (a, b) = (&mut left[i], &mut right[0]);
                let delta: V = std::array::from_fn(|k| a.position[k] - b.position[k]);
                let length = dot(delta, delta).sqrt();
                let normal = if length > 1e-6 {
                    delta.map(|v| v / length)
                } else {
                    [1., 0., 0.]
                };
                let ia = 1. / a.mass;
                let ib = 1. / b.mass;
                let correction = (length - length.clamp(min, max)) / (ia + ib);
                let old = a.position;
                translate_static(
                    a,
                    normal.map(|v| -v * correction * ia),
                    &static_queries,
                    terrain,
                    meshes,
                )?;
                record_motion(paths.as_deref_mut(), a, old);
                let old = b.position;
                translate_static(
                    b,
                    normal.map(|v| v * correction * ib),
                    &static_queries,
                    terrain,
                    meshes,
                )?;
                record_motion(paths.as_deref_mut(), b, old);
                let relative = std::array::from_fn(|k| a.velocity[k] - b.velocity[k]);
                let speed = dot(relative, normal);
                let impulse =
                    if fixed || (length <= min && speed < 0.) || (length >= max && speed > 0.) {
                        -speed / (ia + ib)
                    } else {
                        0.
                    };
                a.velocity = add_scaled(a.velocity, normal, impulse * ia);
                b.velocity = add_scaled(b.velocity, normal, -impulse * ib);
            }
        }
        // Pair and joint corrections can push a body into a static surface.
        for body in &mut bodies {
            recover_static(body, &static_queries, terrain, meshes)?;
        }
        for body in &bodies {
            body.validate()?;
        }
        for body in bodies {
            self.bodies.insert(body.id, body);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamics_checkpoint_preserves_constraints_and_rejects_invalid_topology() {
        let mut dynamics = BoxDynamics::default();
        dynamics
            .insert(body(1, [0., 2., 0.], [1., 0., 0.]))
            .unwrap();
        dynamics.insert(body(2, [2., 2., 0.], [0.; 3])).unwrap();
        dynamics.insert_distance_anchor(3, [5., 2., 0.]).unwrap();
        dynamics
            .add_distance_joint(DistanceJoint {
                a: 1,
                b: 2,
                distance: 2.,
            })
            .unwrap();
        dynamics
            .add_distance_limit(DistanceLimitJoint {
                a: 2,
                b: 3,
                min_distance: 1.,
                max_distance: 4.,
            })
            .unwrap();
        dynamics.set_buoyancy(1, Some(Buoyancy::default())).unwrap();
        dynamics.set_gravity([0., -9.8, 0.]).unwrap();
        let saved = dynamics.encode_checkpoint();
        dynamics.set_velocity(1, [9., 0., 0.]).unwrap();
        let restored = dynamics.decode_checkpoint(&saved).unwrap();
        assert_eq!(restored.encode_checkpoint(), saved);
        assert!(restored
            .decode_checkpoint(&saved.replace("body 1 ", "body 9 "))
            .is_err());
        assert!(restored
            .decode_checkpoint(&format!("{saved}buoyancy 1 1 2\n"))
            .is_err());
        assert!(restored
            .decode_checkpoint(&saved.replace("settings 0 -9.8", "settings NaN -9.8"))
            .is_err());
        assert_ne!(dynamics.body(1), restored.body(1));
    }
    use crate::BoxCollider;
    use gana_core::{Scene, SceneObject, Transform};

    fn body(id: u64, position: V, velocity: V) -> DynamicBox {
        DynamicBox {
            id,
            position,
            velocity,
            half_extents: [0.5; 3],
            mass: 1.,
            restitution: 0.,
            friction: 0.5,
        }
    }

    #[test]
    fn authored_filters_skip_static_hits_and_preserve_later_contacts() {
        let mut scene = Scene::default();
        for (id, x) in [(2, 0.), (3, 3.)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: id.to_string(),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
            scene.box_colliders.push(BoxCollider {
                object: id,
                half_extents: [0.5; 3],
                trigger: false,
                body: None,
            });
        }
        let mut world = CollisionWorld::default();
        world.sync(&scene, &scene.box_colliders).unwrap();
        for continuous in [false, true] {
            let mut dynamics = BoxDynamics::default();
            dynamics.set_gravity([0.; 3]).unwrap();
            dynamics.set_continuous_pairs(continuous);
            dynamics
                .insert(body(1, [-5., 0., 0.], [100., 0., 0.]))
                .unwrap();
            dynamics
                .set_collision_filters(&[
                    BoxCollisionFilter {
                        object: 1,
                        membership: 1,
                        mask: 2,
                    },
                    BoxCollisionFilter {
                        object: 2,
                        membership: 4,
                        mask: 1,
                    },
                    BoxCollisionFilter {
                        object: 3,
                        membership: 2,
                        mask: 1,
                    },
                ])
                .unwrap();
            let saved = dynamics.encode_checkpoint();
            let mut restored = dynamics.decode_checkpoint(&saved).unwrap();
            restored.step(&world, 0.1).unwrap();
            let result = restored.body(1).unwrap();
            assert!((result.position[0] - 2.).abs() < 0.01);
            assert!(result.velocity[0].abs() < 0.01);
        }
    }

    #[test]
    fn authored_filters_control_discrete_and_continuous_dynamic_pairs() {
        let world = CollisionWorld::default();
        for continuous in [false, true] {
            for allowed in [false, true] {
                let mut dynamics = BoxDynamics::default();
                dynamics.set_gravity([0.; 3]).unwrap();
                dynamics.set_continuous_pairs(continuous);
                let (a, b) = if continuous { (-2., 2.) } else { (-0.4, 0.4) };
                let speed = if continuous { 40. } else { 1. };
                dynamics
                    .insert(body(1, [a, 0., 0.], [speed, 0., 0.]))
                    .unwrap();
                dynamics
                    .insert(body(2, [b, 0., 0.], [-speed, 0., 0.]))
                    .unwrap();
                let filters = [
                    BoxCollisionFilter {
                        object: 1,
                        membership: 1,
                        mask: 2,
                    },
                    BoxCollisionFilter {
                        object: 2,
                        membership: 2,
                        mask: if allowed { 1 } else { 0 },
                    },
                ];
                dynamics.set_collision_filters(&filters).unwrap();
                let before = dynamics.filters.clone();
                assert!(dynamics
                    .set_collision_filters(&[filters[0], filters[0]])
                    .is_err());
                assert_eq!(dynamics.filters, before);
                dynamics.step(&world, 0.1).unwrap();
                let velocity = dynamics.body(1).unwrap().velocity[0];
                if allowed {
                    assert!(velocity.abs() < 0.01);
                } else {
                    assert_eq!(velocity, speed);
                    assert!(dynamics.body(1).unwrap().position[0] > a);
                }
            }
        }
    }

    #[test]
    fn stationary_anchors_solve_limits_and_shift_with_bodies() {
        for anchor in [1, 2] {
            let dynamic = 3 - anchor;
            let mut dynamics = BoxDynamics::default();
            dynamics.set_gravity([0.; 3]).unwrap();
            dynamics.insert_distance_anchor(anchor, [0.; 3]).unwrap();
            dynamics
                .insert(body(dynamic, [4., 0., 0.], [2., 0., 0.]))
                .unwrap();
            let joint = DistanceLimitJoint {
                a: 1,
                b: 2,
                min_distance: 1.,
                max_distance: 2.,
            };
            dynamics.add_distance_limit(joint).unwrap();
            dynamics.step(&CollisionWorld::default(), 0.01).unwrap();
            assert!((dynamics.body(dynamic).unwrap().position[0] - 2.).abs() < 0.0001);
            assert!(dynamics.body(dynamic).unwrap().velocity[0].abs() < 0.0001);
            dynamics.shift_origin([1024., 0., 0.]).unwrap();
            assert!(dynamics.distance_limit_diagnostics()[0].error.abs() < 0.0001);
            assert_eq!(
                dynamics.remove_distance_anchor(anchor),
                Some([-1024., 0., 0.])
            );
            assert!(dynamics.distance_limit_diagnostics().is_empty());
        }
    }

    #[test]
    fn pair_sweep_reports_relative_time_normal_and_excludes_overlap() {
        let a = body(1, [-3., 0., 0.], [40., 0., 0.]);
        let b = body(2, [3., 0., 0.], [-10., 0., 0.]);
        let hit = a.sweep_against(&b, 0.09).unwrap();
        assert!(hit.is_none());
        let hit = a.sweep_against(&b, 0.2).unwrap().unwrap();
        assert!((hit.time - 0.1).abs() < 1e-6);
        assert_eq!(hit.normal, [-1., 0., 0.]);
        let reverse = b.sweep_against(&a, 0.2).unwrap().unwrap();
        assert_eq!(reverse.normal, [1., 0., 0.]);
        let overlap = body(3, [-2.5, 0., 0.], [0.; 3]);
        assert!(a.sweep_against(&overlap, 0.2).unwrap().is_none());
        assert!(a.sweep_against(&a, 0.2).is_err());
        assert!(a.sweep_against(&b, f32::NAN).is_err());
    }

    #[test]
    fn continuous_pairs_stop_fast_boxes_from_crossing() {
        let world = CollisionWorld::default();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut a = body(1, [-3., 0., 0.], [80., 0., 0.]);
        let mut b = body(2, [3., 0., 0.], [-80., 0., 0.]);
        a.restitution = 1.;
        b.restitution = 1.;
        dynamics.insert(a).unwrap();
        dynamics.insert(b).unwrap();
        dynamics.step(&world, 0.1).unwrap();
        let a = dynamics.body(1).unwrap();
        let b = dynamics.body(2).unwrap();
        assert!(a.position[0] < -0.5 && b.position[0] > 0.5);
        assert_eq!(a.velocity[0], -80.);
        assert_eq!(b.velocity[0], 80.);
    }

    #[test]
    fn continuous_pairs_recompute_after_static_impact() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 9,
            parent: None,
            mesh: None,
            material: None,
            name: "Wall".into(),
            transform: Transform {
                position: [0., 0., 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 9,
                    half_extents: [0.1, 5., 5.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut a = body(1, [-2., 0., 0.], [80., 0., 0.]);
        let mut b = body(2, [-4., 0., 0.], [0.; 3]);
        a.restitution = 1.;
        b.restitution = 1.;
        dynamics.insert(a).unwrap();
        dynamics.insert(b).unwrap();
        dynamics.step(&world, 0.1).unwrap();
        assert!(dynamics.body(1).unwrap().position[0] <= -0.599);
        assert!(dynamics.body(2).unwrap().velocity[0] < 0.);
    }

    #[test]
    fn velocity_and_impulse_updates_are_validated_atomically() {
        let mut dynamics = BoxDynamics::default();
        let mut b = body(1, [0.; 3], [1., 0., 0.]);
        b.mass = 2.;
        dynamics.insert(b).unwrap();
        dynamics.apply_impulse(1, [4., -2., 0.]).unwrap();
        assert_eq!(dynamics.body(1).unwrap().velocity, [3., -1., 0.]);
        let before = *dynamics.body(1).unwrap();
        assert!(dynamics.set_velocity(1, [f32::NAN, 0., 0.]).is_err());
        assert!(dynamics.apply_impulse(1, [f32::INFINITY, 0., 0.]).is_err());
        assert!(dynamics.apply_impulse(1, [1e10, 0., 0.]).is_err());
        assert!(dynamics.set_velocity(99, [0.; 3]).is_err());
        assert_eq!(*dynamics.body(1).unwrap(), before);
        dynamics.set_velocity(1, [0.; 3]).unwrap();
        assert_eq!(dynamics.body(1).unwrap().velocity, [0.; 3]);
    }

    #[test]
    fn continuous_impact_budget_failure_leaves_bodies_unchanged() {
        let mut scene = Scene::default();
        for (id, x) in [(10, -0.61), (11, 0.61)] {
            scene.objects.push(SceneObject {
                id,
                parent: None,
                mesh: None,
                material: None,
                name: format!("Wall {id}"),
                transform: Transform {
                    position: [x, 0., 0.],
                    ..Default::default()
                },
            });
        }
        let mut world = CollisionWorld::default();
        let walls: Vec<_> = [10, 11]
            .into_iter()
            .map(|object| BoxCollider {
                object,
                half_extents: [0.1, 5., 5.],
                trigger: false,
                body: None,
            })
            .collect();
        world.sync(&scene, &walls).unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut b = body(1, [0.; 3], [100., 0., 0.]);
        b.restitution = 1.;
        dynamics.insert(b).unwrap();
        let error = dynamics.step(&world, 0.1).unwrap_err();
        assert!(error.contains("impact budget"));
        assert_eq!(*dynamics.body(1).unwrap(), b);
    }

    #[test]
    fn continuous_motion_trace_preserves_pair_bounces() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut a = body(1, [-3., 0., 0.], [80., 0., 0.]);
        let mut b = body(2, [3., 0., 0.], [-80., 0., 0.]);
        a.restitution = 1.;
        b.restitution = 1.;
        dynamics.insert(a).unwrap();
        dynamics.insert(b).unwrap();
        let paths = dynamics
            .step_with_scene_traced(
                &CollisionWorld::default(),
                &TerrainCollision::default(),
                &MeshCollision::default(),
                0.1,
                None,
            )
            .unwrap();
        let path = &paths[&1];
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].1, path[1].0);
        assert!(path[0].1[0] > path[0].0[0]);
        assert!(path[1].1[0] < path[1].0[0]);
    }

    #[test]
    fn continuous_pairs_recover_initial_overlap_before_motion() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(1, [0.; 3], [20., 0., 0.])).unwrap();
        dynamics.insert(body(2, [0.75, 0., 0.], [0.; 3])).unwrap();
        dynamics.step(&CollisionWorld::default(), 0.1).unwrap();
        let a = dynamics.body(1).unwrap();
        let b = dynamics.body(2).unwrap();
        assert!(a.position[0] < b.position[0]);
        assert!((a.velocity[0] - b.velocity[0]).abs() < 0.001);
    }

    #[test]
    fn continuous_pairs_propagate_a_three_body_chain() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_continuous_pairs(true);
        dynamics.set_gravity([0.; 3]).unwrap();
        for (id, x, speed) in [(1, -4., 90.), (2, 0., 0.), (3, 4., 0.)] {
            let mut b = body(id, [x, 0., 0.], [speed, 0., 0.]);
            b.restitution = 1.;
            dynamics.insert(b).unwrap();
        }
        dynamics.step(&CollisionWorld::default(), 0.1).unwrap();
        assert!(dynamics.body(3).unwrap().velocity[0] > 89.);
        assert!(dynamics.body(1).unwrap().position[0] < dynamics.body(2).unwrap().position[0]);
    }

    #[test]
    fn pair_sweep_ignores_parallel_touch_and_detects_inward_touch() {
        let a = body(1, [0.; 3], [0., 2., 0.]);
        let b = body(2, [1., 0., 0.], [0.; 3]);
        assert!(a.sweep_against(&b, 1.).unwrap().is_none());
        let a = body(1, [0.; 3], [2., 0., 0.]);
        let hit = a.sweep_against(&b, 1.).unwrap().unwrap();
        assert_eq!(hit.time, 0.);
        assert_eq!(hit.normal, [-1., 0., 0.]);
    }

    #[test]
    fn water_drag_and_failed_samples_are_atomic() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(1, [0.; 3], [4., 0., 0.])).unwrap();
        let settings = Buoyancy {
            density_ratio: 1.,
            drag: 10.,
        };
        dynamics.set_buoyancy(1, Some(settings)).unwrap();
        let before = *dynamics.body(1).unwrap();
        let world = CollisionWorld::default();
        let terrain = TerrainCollision::new(&Scene::default()).unwrap();
        assert!(dynamics
            .step_with_water(&world, &terrain, 0.1, &|_| Err("sample failed".into()))
            .is_err());
        assert_eq!(*dynamics.body(1).unwrap(), before);
        dynamics
            .step_with_water(&world, &terrain, 0.1, &|_| {
                Ok(Some(gana_core::WaterHit {
                    object: 9,
                    surface: [0., 1., 0.],
                    normal: [0., 1., 0.],
                    depth: 1.5,
                }))
            })
            .unwrap();
        assert!(dynamics.body(1).unwrap().velocity[0] < 2.);
        assert!(dynamics.set_buoyancy(99, Some(settings)).is_err());
        dynamics.remove(1);
        assert!(!dynamics.has_buoyancy());
    }

    #[test]
    fn distance_limits_allow_free_motion_and_resist_only_outward_speed() {
        let world = CollisionWorld::default();
        for (position, speed, expected_position, expected_speed) in [
            (4., 2., 4.2, 2.),
            (6.1, 2., 6., 0.),
            (6.1, -2., 5.9, -2.),
            (1.9, -2., 2., 0.),
            (1.9, 2., 2.1, 2.),
        ] {
            let mut dynamics = BoxDynamics::default();
            dynamics.set_gravity([0.; 3]).unwrap();
            dynamics.insert(body(1, [0.; 3], [0.; 3])).unwrap();
            dynamics
                .insert(body(2, [position, 0., 0.], [speed, 0., 0.]))
                .unwrap();
            dynamics
                .add_distance_limit(DistanceLimitJoint {
                    a: 2,
                    b: 1,
                    min_distance: 2.,
                    max_distance: 6.,
                })
                .unwrap();
            dynamics.step(&world, 0.1).unwrap();
            let a = dynamics.body(1).unwrap();
            let b = dynamics.body(2).unwrap();
            assert!((b.position[0] - a.position[0] - expected_position).abs() < 1e-4);
            assert!((b.velocity[0] - a.velocity[0] - expected_speed).abs() < 1e-4);
            assert!(dynamics.distance_limit_diagnostics()[0].error.abs() < 1e-4);
        }
    }

    #[test]
    fn distance_limits_validate_pairs_and_follow_body_removal() {
        let mut dynamics = BoxDynamics::default();
        dynamics.insert(body(1, [0.; 3], [0.; 3])).unwrap();
        dynamics.insert(body(2, [4., 0., 0.], [0.; 3])).unwrap();
        let joint = DistanceLimitJoint {
            a: 2,
            b: 1,
            min_distance: 2.,
            max_distance: 3.,
        };
        assert!(dynamics
            .add_distance_limit(DistanceLimitJoint {
                max_distance: f32::NAN,
                ..joint
            })
            .is_err());
        assert!(dynamics
            .add_distance_limit(DistanceLimitJoint {
                max_distance: 1.,
                ..joint
            })
            .is_err());
        dynamics.add_distance_limit(joint).unwrap();
        assert_eq!(dynamics.distance_limit_diagnostics()[0].error, 1.);
        assert!(dynamics.add_distance_limit(joint).is_err());
        assert!(dynamics
            .add_distance_joint(DistanceJoint {
                a: 1,
                b: 2,
                distance: 3.
            })
            .is_err());
        dynamics.remove(2);
        assert!(dynamics.distance_limit_diagnostics().is_empty());
        assert!(dynamics.remove_distance_limit(1, 2).is_none());
    }

    #[test]
    fn distance_joints_preserve_length_and_are_removed_with_bodies() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(1, [0.; 3], [0.; 3])).unwrap();
        dynamics
            .insert(body(2, [4., 0., 0.], [2., 0., 0.]))
            .unwrap();
        let joint = DistanceJoint {
            a: 2,
            b: 1,
            distance: 3.,
        };
        dynamics.add_distance_joint(joint).unwrap();
        assert!(dynamics.add_distance_joint(joint).is_err());
        assert!(dynamics
            .add_distance_joint(DistanceJoint {
                a: 1,
                b: 9,
                distance: 1.
            })
            .is_err());
        dynamics.step(&CollisionWorld::default(), 1. / 60.).unwrap();
        let a = dynamics.body(1).unwrap();
        let b = dynamics.body(2).unwrap();
        assert!((b.position[0] - a.position[0] - 3.).abs() < 0.001);
        assert!((b.velocity[0] - a.velocity[0]).abs() < 0.001);
        dynamics.remove(1);
        assert!(dynamics.remove_distance_joint(1, 2).is_none());
    }

    #[test]
    fn distance_joint_diagnostics_report_error_speed_and_coincident_centers() {
        let mut dynamics = BoxDynamics::default();
        dynamics.insert(body(1, [0.; 3], [1., 0., 0.])).unwrap();
        dynamics.insert(body(2, [4., 0., 0.], [0.; 3])).unwrap();
        dynamics.insert(body(3, [0.; 3], [0.; 3])).unwrap();
        dynamics
            .add_distance_joint(DistanceJoint {
                a: 2,
                b: 1,
                distance: 3.,
            })
            .unwrap();
        dynamics
            .add_distance_joint(DistanceJoint {
                a: 1,
                b: 3,
                distance: 2.,
            })
            .unwrap();
        let diagnostics = dynamics.distance_joint_diagnostics();
        assert_eq!(diagnostics[0].joint.a, 1);
        assert_eq!(diagnostics[0].joint.b, 2);
        assert_eq!(diagnostics[0].current_distance, 4.);
        assert_eq!(diagnostics[0].error, 1.);
        assert_eq!(diagnostics[0].axial_speed, Some(-1.));
        assert_eq!(diagnostics[1].error, -2.);
        assert_eq!(diagnostics[1].axial_speed, None);
        assert_eq!(diagnostics, dynamics.distance_joint_diagnostics());
    }

    #[test]
    fn additional_solver_passes_reduce_joint_chain_error() {
        let chain = |iterations| {
            let mut dynamics = BoxDynamics::default();
            assert_eq!(dynamics.solver_iterations(), 4);
            assert!(dynamics.set_solver_iterations(0).is_err());
            assert!(dynamics.set_solver_iterations(33).is_err());
            assert_eq!(dynamics.solver_iterations(), 4);
            dynamics.set_solver_iterations(iterations).unwrap();
            dynamics.set_gravity([0.; 3]).unwrap();
            for id in 1..=6 {
                dynamics
                    .insert(body(id, [id as f32 * 4., 0., 0.], [0.; 3]))
                    .unwrap();
            }
            for id in 1..6 {
                dynamics
                    .add_distance_joint(DistanceJoint {
                        a: id,
                        b: id + 1,
                        distance: 2.,
                    })
                    .unwrap();
            }
            dynamics.step(&CollisionWorld::default(), 1. / 60.).unwrap();
            dynamics
                .distance_joint_diagnostics()
                .iter()
                .map(|d| d.error.abs())
                .sum::<f32>()
        };
        let low = chain(1);
        let high = chain(16);
        assert!(high < low * 0.1, "low={low}, high={high}");
    }

    #[test]
    #[ignore = "synthetic solver cost benchmark, run with --release --ignored --nocapture"]
    fn benchmark_distance_chain_solver_passes() {
        use std::time::Instant;
        for iterations in [1, 4, 16] {
            let mut dynamics = BoxDynamics::default();
            dynamics.set_solver_iterations(iterations).unwrap();
            dynamics.set_gravity([0.; 3]).unwrap();
            for id in 1..=64 {
                dynamics
                    .insert(body(id, [id as f32 * 2.1, 0., 0.], [0.; 3]))
                    .unwrap();
            }
            for id in 1..64 {
                dynamics
                    .add_distance_joint(DistanceJoint {
                        a: id,
                        b: id + 1,
                        distance: 2.,
                    })
                    .unwrap();
            }
            let world = CollisionWorld::default();
            let start = Instant::now();
            for _ in 0..100 {
                dynamics.step(&world, 1. / 60.).unwrap();
            }
            let elapsed = start.elapsed();
            let error: f32 = dynamics
                .distance_joint_diagnostics()
                .iter()
                .map(|d| d.error.abs())
                .sum();
            eprintln!("passes={iterations} elapsed={elapsed:?} total_error={error}");
        }
    }

    #[test]
    fn embedded_boxes_recover_from_terrain_and_registered_meshes() {
        use gana_core::{HeightField, MeshAsset, TerrainAsset};
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Floor".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Floor".into(),
            transform: Transform::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let meshes = MeshCollision::from_scene(&scene, &[1]).unwrap();
        for use_mesh in [false, true] {
            let mut dynamics = BoxDynamics::default();
            dynamics.set_gravity([0.; 3]).unwrap();
            dynamics
                .insert(body(2, [0.2, 0.25, 0.1], [0., -1., 0.]))
                .unwrap();
            let empty_terrain = TerrainCollision::default();
            let empty_mesh = MeshCollision::default();
            let (t, m) = if use_mesh {
                (&empty_terrain, &meshes)
            } else {
                (&terrain, &empty_mesh)
            };
            dynamics
                .step_with_scene(&CollisionWorld::default(), t, m, 1. / 60., None)
                .unwrap();
            let result = dynamics.body(2).unwrap();
            assert!((result.position[1] - 0.501).abs() < 0.002, "{result:?}");
            assert!(result.velocity[1] >= -0.001);
        }
    }

    #[test]
    fn joint_corrections_do_not_leave_boxes_inside_static_floor() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Floor".into(),
            transform: Transform {
                position: [0., -0.5, 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [10., 0.5, 10.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        dynamics.insert(body(2, [0., 0.5, 0.], [0.; 3])).unwrap();
        dynamics.insert(body(3, [0., 2., 0.], [0.; 3])).unwrap();
        dynamics
            .add_distance_joint(DistanceJoint {
                a: 2,
                b: 3,
                distance: 4.,
            })
            .unwrap();
        dynamics.step(&world, 1. / 60.).unwrap();
        for id in [2, 3] {
            assert!(dynamics.body(id).unwrap().position[1] >= 0.499);
        }
    }

    #[test]
    fn fast_box_cannot_cross_a_terrain_ridge() {
        use gana_core::{HeightField, MeshAsset, TerrainAsset};
        let heights = (0..25).map(|i| if i % 5 == 2 { 3. } else { 0. }).collect();
        let field = HeightField::new(5, 5, 1., heights).unwrap();
        let mut scene = Scene::default();
        let mesh = scene
            .add_asset(MeshAsset::new("Ridge".into(), field.to_mesh().unwrap()).unwrap())
            .unwrap();
        scene.terrains.push(TerrainAsset { mesh, field });
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: Some(mesh),
            material: None,
            name: "Ridge".into(),
            transform: Transform::default(),
        });
        let terrain = TerrainCollision::new(&scene).unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut fast = body(2, [-2., 2., 0.], [80., 0., 0.]);
        fast.friction = 0.;
        dynamics.insert(fast).unwrap();
        dynamics
            .step_with_terrain(&CollisionWorld::default(), &terrain, 0.05)
            .unwrap();
        let result = dynamics.body(2).unwrap();
        assert!(result.position[0] < 1., "{result:?}");
        assert!(result.velocity[1] > 0., "{result:?}");
    }

    #[test]
    fn falling_box_lands_on_static_floor() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Floor".into(),
            transform: Transform {
                position: [0., -0.5, 0.],
                ..Default::default()
            },
        });
        let mut world = CollisionWorld::default();
        world
            .sync(
                &scene,
                &[BoxCollider {
                    object: 1,
                    half_extents: [10., 0.5, 10.],
                    trigger: false,
                    body: None,
                }],
            )
            .unwrap();
        let mut dynamics = BoxDynamics::default();
        dynamics.insert(body(1, [0., 3., 0.], [0.; 3])).unwrap();
        for _ in 0..120 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        let landed = dynamics.body(1).unwrap();
        assert!((landed.position[1] - 0.5).abs() < 0.01);
        assert!(landed.velocity[1].abs() < 0.01);
    }

    #[test]
    fn dynamic_contacts_transfer_momentum_and_validate_atomically() {
        let world = CollisionWorld::default();
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        let mut a = body(1, [-0.55, 0., 0.], [1., 0., 0.]);
        let mut b = body(2, [0.55, 0., 0.], [-1., 0., 0.]);
        a.restitution = 1.;
        b.restitution = 1.;
        dynamics.insert(a).unwrap();
        dynamics.insert(b).unwrap();
        assert!(dynamics.insert(a).is_err());
        for _ in 0..10 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        assert!(dynamics.body(1).unwrap().velocity[0] < -0.99);
        assert!(dynamics.body(2).unwrap().velocity[0] > 0.99);
        let before = *dynamics.body(1).unwrap();
        assert!(dynamics.step(&world, f32::NAN).is_err());
        assert_eq!(*dynamics.body(1).unwrap(), before);
        assert!(dynamics.set_gravity([f32::NAN; 3]).is_err());
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn resting_terrain_boxes_benchmark() {
        use gana_core::{HeightField, MeshAsset, TerrainAsset};
        let field = HeightField::flat(65, 65, 1., 0.).unwrap();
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
        let mut dynamics = BoxDynamics::default();
        for i in 0..1024 {
            dynamics
                .insert(body(
                    i + 1,
                    [
                        (i % 32) as f32 * 2. - 31.,
                        0.501,
                        (i / 32) as f32 * 2. - 31.,
                    ],
                    [0.; 3],
                ))
                .unwrap();
        }
        let world = CollisionWorld::default();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            dynamics
                .step_with_terrain(&world, &terrain, 1. / 60.)
                .unwrap();
        }
        println!(
            "1024 separated resting boxes on flat terrain, mean step: {:?}",
            start.elapsed() / 50
        );
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn continuous_box_pairs_benchmark() {
        let world = CollisionWorld::default();
        for (count, impacts) in [(1024, false), (64, true)] {
            for continuous in [false, true] {
                let mut initial = BoxDynamics::default();
                initial.set_gravity([0.; 3]).unwrap();
                initial.set_continuous_pairs(continuous);
                for i in 0..count {
                    let (x, speed) = if impacts {
                        (
                            (i / 2) as f32 * 5. + (i % 2) as f32 * 1.2,
                            if i % 2 == 0 { 20. } else { -20. },
                        )
                    } else {
                        (i as f32 * 3., 0.)
                    };
                    let mut b = body(i + 1, [x, 0., 0.], [speed, 0., 0.]);
                    b.restitution = 1.;
                    initial.insert(b).unwrap();
                }
                let mut elapsed = std::time::Duration::ZERO;
                for _ in 0..50 {
                    let mut sample = initial.clone();
                    let start = std::time::Instant::now();
                    sample.step(&world, 1. / 60.).unwrap();
                    elapsed += start.elapsed();
                    std::hint::black_box(sample);
                }
                println!(
                    "{count} boxes, impacts={impacts}, continuous={continuous}: {:?} mean step",
                    elapsed / 50
                );
            }
        }
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn separated_dynamic_boxes_benchmark() {
        let mut dynamics = BoxDynamics::default();
        dynamics.set_gravity([0.; 3]).unwrap();
        for id in 1..=1024 {
            dynamics
                .insert(body(id, [id as f32 * 3., 0., 0.], [0.; 3]))
                .unwrap();
        }
        let world = CollisionWorld::default();
        let start = std::time::Instant::now();
        for _ in 0..50 {
            dynamics.step(&world, 1. / 60.).unwrap();
        }
        println!(
            "1024 separated dynamic boxes, mean step: {:?}",
            start.elapsed() / 50
        );
    }
}
