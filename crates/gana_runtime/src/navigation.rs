use gana_core::{HeightField, PartitionBounds, WorldPartition};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::sync::Arc;

#[path = "navigation_agent.rs"]
mod agent;
pub use agent::{NavAgent, NavAgentState};
#[path = "navigation_crowd.rs"]
mod crowd;
#[path = "navigation_io.rs"]
mod io;
pub use crowd::{CrowdStep, NavCrowd};

type Point = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPoint {
    pub polygon: usize,
    pub position: Point,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavPath {
    pub polygons: Vec<usize>,
    pub points: Vec<Point>,
}

/// One polygon reached by a bounded navigation search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavReachable {
    pub polygon: usize,
    pub cost: f32,
}

/// Reachable polygons ordered by cost, then polygon ID.
#[derive(Clone, Debug, PartialEq)]
pub struct NavReachability {
    pub polygons: Vec<NavReachable>,
    /// True when the result limit omitted additional polygons within the cost budget.
    pub truncated: bool,
}

/// Per-query polygon exclusions and traversal cost multipliers.
/// Multipliers are at least one so the A* distance heuristic remains admissible.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavQueryFilter {
    excluded: BTreeSet<usize>,
    costs: BTreeMap<usize, f32>,
    excluded_areas: u32,
    area_costs: BTreeMap<u8, f32>,
}

impl NavQueryFilter {
    /// Set whether polygons with this area ID are traversable. Area 0 is the default.
    pub fn set_area_excluded(&mut self, area: u8, excluded: bool) -> Result<(), String> {
        if area >= 32 {
            return Err("Navigation area must be between 0 and 31".into());
        }
        let bit = 1u32 << area;
        if excluded {
            self.excluded_areas |= bit;
        } else {
            self.excluded_areas &= !bit;
        }
        Ok(())
    }

    /// Set a multiplier for an area. It is multiplied by any polygon multiplier.
    pub fn set_area_cost(&mut self, area: u8, multiplier: f32) -> Result<(), String> {
        if area >= 32 || !(1.0..=10_000.0).contains(&multiplier) {
            return Err("Invalid navigation area or cost".into());
        }
        if multiplier == 1. {
            self.area_costs.remove(&area);
        } else {
            self.area_costs.insert(area, multiplier);
        }
        Ok(())
    }

    fn traversal_cost(&self, polygon: usize, area: u8) -> f32 {
        self.cost(polygon) * self.area_costs.get(&area).copied().unwrap_or(1.)
    }

    pub fn set_excluded(&mut self, polygon: usize, excluded: bool) {
        if excluded {
            self.excluded.insert(polygon);
        } else {
            self.excluded.remove(&polygon);
        }
    }

    pub fn set_cost(&mut self, polygon: usize, multiplier: f32) -> Result<(), String> {
        if !(1.0..=10_000.0).contains(&multiplier) {
            return Err("Navigation cost must be between 1 and 10000".into());
        }
        if multiplier == 1. {
            self.costs.remove(&polygon);
        } else {
            self.costs.insert(polygon, multiplier);
        }
        Ok(())
    }

    pub fn cost(&self, polygon: usize) -> f32 {
        self.costs.get(&polygon).copied().unwrap_or(1.)
    }

    pub(crate) fn validate(&self, count: usize) -> Result<(), String> {
        if self
            .excluded
            .iter()
            .chain(self.costs.keys())
            .any(|&p| p >= count)
        {
            return Err("Navigation filter polygon is out of range".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavObstacle {
    min: Point,
    max: Point,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavBuildSettings {
    pub max_slope_degrees: f32,
    pub agent_radius: f32,
}

impl Default for NavBuildSettings {
    fn default() -> Self {
        Self {
            max_slope_degrees: 45.,
            agent_radius: 0.,
        }
    }
}

impl NavObstacle {
    pub fn new(min: Point, max: Point) -> Result<Self, String> {
        if !min.iter().chain(&max).all(|v| v.is_finite()) || (0..3).any(|i| min[i] > max[i]) {
            return Err("Invalid navigation obstacle bounds".into());
        }
        Ok(Self { min, max })
    }
}

/// Dynamic polygon exclusions owned by one navigation mesh.
pub struct NavObstacles<'a> {
    mesh: &'a NavMesh,
    identity: Arc<()>,
    obstacles: BTreeMap<u64, BTreeSet<usize>>,
    counts: BTreeMap<usize, usize>,
    blocked: BTreeSet<usize>,
    revision: u64,
}

impl<'a> NavObstacles<'a> {
    pub fn new(mesh: &'a NavMesh) -> Self {
        Self {
            mesh,
            identity: Arc::new(()),
            obstacles: BTreeMap::new(),
            counts: BTreeMap::new(),
            blocked: BTreeSet::new(),
            revision: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn blocked(&self) -> &BTreeSet<usize> {
        &self.blocked
    }

    /// Transfer polygon exclusions to an equivalent shifted mesh. The new set
    /// has a distinct identity, so agents must also be rebound explicitly.
    pub fn rebind_shifted<'b>(
        &self,
        mesh: &'b NavMesh,
        delta: Point,
    ) -> Result<NavObstacles<'b>, String> {
        if !mesh.is_shifted_from(self.mesh, delta) {
            return Err("Navigation mesh does not match the shifted source".into());
        }
        Ok(NavObstacles {
            mesh,
            identity: Arc::new(()),
            obstacles: self.obstacles.clone(),
            counts: self.counts.clone(),
            blocked: self.blocked.clone(),
            revision: self.revision,
        })
    }

    pub(crate) fn check_shifted(&self, new: &NavObstacles<'_>, delta: Point) -> Result<(), String> {
        if !new.mesh.is_shifted_from(self.mesh, delta)
            || self.obstacles != new.obstacles
            || self.revision != new.revision
        {
            return Err("Navigation obstacle set does not match the shifted source".into());
        }
        Ok(())
    }

    /// Replace an obstacle atomically. Overlapping obstacles retain their exclusions.
    pub fn set_box(&mut self, id: u64, bounds: NavObstacle) -> Result<bool, String> {
        if id == 0 {
            return Err("Invalid navigation obstacle ID".into());
        }
        let polygons = self.mesh.overlapping(bounds);
        if self.obstacles.get(&id) == Some(&polygons) {
            return Ok(false);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or("Navigation revision limit reached")?;
        if let Some(old) = self.obstacles.remove(&id) {
            self.release(old);
        }
        for &polygon in &polygons {
            *self.counts.entry(polygon).or_default() += 1;
            self.blocked.insert(polygon);
        }
        self.obstacles.insert(id, polygons);
        self.revision = revision;
        Ok(true)
    }

    fn release(&mut self, polygons: BTreeSet<usize>) {
        for polygon in polygons {
            let count = self.counts.get_mut(&polygon).unwrap();
            *count -= 1;
            if *count == 0 {
                self.counts.remove(&polygon);
                self.blocked.remove(&polygon);
            }
        }
    }

    pub fn remove(&mut self, id: u64) -> Result<bool, String> {
        if !self.obstacles.contains_key(&id) {
            return Ok(false);
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or("Navigation revision limit reached")?;
        let polygons = self.obstacles.remove(&id).unwrap();
        self.release(polygons);
        self.revision = revision;
        Ok(true)
    }

    pub fn path(&self, start: Point, end: Point, max_snap: f32) -> Result<Option<NavPath>, String> {
        self.mesh.path(start, end, max_snap, &self.blocked)
    }

    pub fn path_with_filter(
        &self,
        start: Point,
        end: Point,
        max_snap: f32,
        filter: &NavQueryFilter,
    ) -> Result<Option<NavPath>, String> {
        self.mesh
            .path_with_filter(start, end, max_snap, &self.blocked, filter)
    }

    pub fn reachable(
        &self,
        start: Point,
        max_snap: f32,
        max_cost: f32,
        max_polygons: usize,
        filter: &NavQueryFilter,
    ) -> Result<Option<NavReachability>, String> {
        self.mesh.reachable(
            start,
            max_snap,
            max_cost,
            max_polygons,
            &self.blocked,
            filter,
        )
    }
}

/// A connected mesh of convex, Y-up walkable polygons.
#[derive(Clone, Debug)]
pub struct NavMesh {
    vertices: Vec<Point>,
    polygons: Vec<Vec<u32>>,
    areas: Vec<u8>,
    area_polygons: BTreeMap<u8, BTreeSet<usize>>,
    centers: Vec<Point>,
    // Each neighbor includes the two vertices of the shared portal.
    neighbors: Vec<Vec<(usize, [u32; 2])>>,
    index: Option<WorldPartition>,
}

fn cross(a: Point, b: Point, c: Point) -> f32 {
    (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])
}

fn distance(a: Point, b: Point) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

// Clip a triangle against the six box planes. A point or edge on a plane counts.
fn triangle_intersects_box(triangle: [Point; 3], min: Point, max: Point) -> bool {
    let mut polygon: Vec<[f64; 3]> = triangle.into_iter().map(|p| p.map(f64::from)).collect();
    for axis in 0..3 {
        for (plane, lower) in [(f64::from(min[axis]), true), (f64::from(max[axis]), false)] {
            if polygon.is_empty() {
                return false;
            }
            let inside = |p: [f64; 3]| {
                if lower {
                    p[axis] >= plane
                } else {
                    p[axis] <= plane
                }
            };
            let mut clipped = Vec::with_capacity(polygon.len() + 1);
            let mut previous = *polygon.last().unwrap();
            for &current in &polygon {
                if inside(previous) != inside(current) {
                    let t = (plane - previous[axis]) / (current[axis] - previous[axis]);
                    let mut intersection =
                        std::array::from_fn(|i| previous[i] + t * (current[i] - previous[i]));
                    intersection[axis] = plane;
                    clipped.push(intersection);
                }
                if inside(current) {
                    clipped.push(current);
                }
                previous = current;
            }
            polygon = clipped;
        }
    }
    !polygon.is_empty()
}

fn same_xz(a: Point, b: Point) -> bool {
    (a[0] - b[0]).abs() < 1e-5 && (a[2] - b[2]).abs() < 1e-5
}

/// String-pull a corridor of left and right portal endpoints in the XZ plane.
fn funnel(start: Point, end: Point, portals: &[[Point; 2]]) -> Vec<Point> {
    let mut gates = Vec::with_capacity(portals.len() + 2);
    gates.push([start, start]);
    gates.extend_from_slice(portals);
    gates.push([end, end]);
    let (mut apex, mut left, mut right) = (start, start, start);
    let (mut apex_index, mut left_index, mut right_index) = (0, 0, 0);
    let mut points = vec![start];
    let mut i = 1;
    while i < gates.len() {
        let [new_left, new_right] = gates[i];
        if cross(apex, right, new_right) >= 0. {
            if same_xz(apex, right) || cross(apex, left, new_right) < 0. {
                right = new_right;
                right_index = i;
            } else {
                if left_index <= apex_index {
                    break;
                }
                points.push(left);
                apex = left;
                apex_index = left_index;
                left = apex;
                right = apex;
                left_index = apex_index;
                right_index = apex_index;
                i = apex_index + 1;
                continue;
            }
        }
        if cross(apex, left, new_left) <= 0. {
            if same_xz(apex, left) || cross(apex, right, new_left) > 0. {
                left = new_left;
                left_index = i;
            } else {
                if right_index <= apex_index {
                    break;
                }
                points.push(right);
                apex = right;
                apex_index = right_index;
                left = apex;
                right = apex;
                left_index = apex_index;
                right_index = apex_index;
                i = apex_index + 1;
                continue;
            }
        }
        i += 1;
    }
    if i < gates.len() {
        // Degenerate portals can still be traversed safely through their midpoints.
        points.truncate(1);
        for &[left, right] in portals {
            points.push(std::array::from_fn(|axis| (left[axis] + right[axis]) * 0.5));
        }
    }
    if !same_xz(*points.last().unwrap(), end) || points.len() == 1 {
        points.push(end);
    } else {
        *points.last_mut().unwrap() = end;
    }
    points.dedup_by(|a, b| same_xz(*a, *b));
    points
}

#[derive(Clone, Copy, Debug)]
struct Open {
    polygon: usize,
    score: f32,
    cost: f32,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .total_cmp(&self.score)
            .then_with(|| other.cost.total_cmp(&self.cost))
            .then_with(|| other.polygon.cmp(&self.polygon))
    }
}

impl NavMesh {
    /// Create an equivalent mesh in the new local frame, preserving polygon IDs.
    /// Invalid or collapsed geometry is rejected before returning the new mesh.
    pub fn shifted_origin(&self, delta: Point) -> Result<Self, String> {
        let vertices = self
            .vertices
            .iter()
            .map(|&p| crate::spatial_origin::shifted_position(p, delta))
            .collect::<Result<Vec<_>, _>>()?;
        let mut shifted = Self::new(vertices, self.polygons.clone())?;
        shifted.areas.clone_from(&self.areas);
        shifted.area_polygons.clone_from(&self.area_polygons);
        Ok(shifted)
    }

    fn is_shifted_from(&self, source: &Self, delta: Point) -> bool {
        delta.iter().all(|v| v.is_finite())
            && self.polygons == source.polygons
            && self.areas == source.areas
            && self.vertices.len() == source.vertices.len()
            && self.vertices.iter().zip(&source.vertices).all(|(&a, &b)| {
                crate::spatial_origin::shifted_position(b, delta).is_ok_and(|shifted| shifted == a)
            })
    }

    /// Sample a point from a reachability result, weighted by horizontal polygon area.
    /// Supply three independent values in [0, 1). The budget applies to polygon
    /// center costs, so the sampled point can lie beyond the exact travel budget.
    pub fn sample_reachable(
        &self,
        reachable: &NavReachability,
        random: [f32; 3],
    ) -> Result<Option<NavPoint>, String> {
        if random.iter().any(|v| !(0.0..1.0).contains(v)) {
            return Err("Navigation sample values must be in [0, 1)".into());
        }
        let mut seen = BTreeSet::new();
        let mut triangles = Vec::new();
        let mut total = 0f64;
        for entry in &reachable.polygons {
            let polygon = self
                .polygons
                .get(entry.polygon)
                .ok_or("Navigation sample polygon is out of range")?;
            if !seen.insert(entry.polygon) {
                return Err("Duplicate navigation sample polygon".into());
            }
            let a = self.vertices[polygon[0] as usize];
            for i in 1..polygon.len() - 1 {
                let b = self.vertices[polygon[i] as usize];
                let c = self.vertices[polygon[i + 1] as usize];
                let dx = |p: Point| f64::from(p[0]) - f64::from(a[0]);
                let dz = |p: Point| f64::from(p[2]) - f64::from(a[2]);
                let area = (dx(b) * dz(c) - dz(b) * dx(c)).abs();
                if area > 0. {
                    total += area;
                    triangles.push((total, entry.polygon, [a, b, c]));
                }
            }
        }
        if triangles.is_empty() {
            return Ok(None);
        }
        let selection = f64::from(random[0]) * total;
        let index = triangles
            .partition_point(|(limit, _, _)| *limit <= selection)
            .min(triangles.len() - 1);
        let (_, polygon, [a, b, c]) = triangles[index];
        let root = random[1].sqrt();
        let weights = [1. - root, root * (1. - random[2]), root * random[2]];
        let position = std::array::from_fn(|axis| {
            a[axis] * weights[0] + b[axis] * weights[1] + c[axis] * weights[2]
        });
        Ok(Some(NavPoint { polygon, position }))
    }

    pub fn polygons(&self) -> impl Iterator<Item = &[u32]> {
        self.polygons.iter().map(Vec::as_slice)
    }

    pub fn polygon_area(&self, polygon: usize) -> Option<u8> {
        self.areas.get(polygon).copied()
    }

    /// Assign one of 32 semantic areas to a polygon.
    pub fn set_polygon_area(&mut self, polygon: usize, area: u8) -> Result<(), String> {
        if area >= 32 {
            return Err("Navigation area must be between 0 and 31".into());
        }
        let old = *self
            .areas
            .get(polygon)
            .ok_or("Navigation polygon is out of range")?;
        if old == area {
            return Ok(());
        }
        if old != 0 {
            let members = self
                .area_polygons
                .get_mut(&old)
                .expect("Navigation area index is inconsistent");
            members.remove(&polygon);
            if members.is_empty() {
                self.area_polygons.remove(&old);
            }
        }
        if area != 0 {
            self.area_polygons.entry(area).or_default().insert(polygon);
        }
        self.areas[polygon] = area;
        Ok(())
    }

    /// Apply a batch of area assignments atomically. Duplicate polygon IDs are rejected.
    pub fn set_polygon_areas(&mut self, assignments: &[(usize, u8)]) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for &(polygon, area) in assignments {
            if polygon >= self.areas.len() || area >= 32 || !seen.insert(polygon) {
                return Err("Invalid or duplicate navigation area assignment".into());
            }
        }
        for &(polygon, area) in assignments {
            self.set_polygon_area(polygon, area)?;
        }
        Ok(())
    }

    /// Return polygons whose triangle fans intersect the inclusive world-space box.
    pub fn polygons_in_box(&self, min: Point, max: Point) -> Result<BTreeSet<usize>, String> {
        let bounds = NavObstacle::new(min, max)?;
        Ok(self
            .overlapping(bounds)
            .into_iter()
            .filter(|&index| {
                let polygon = &self.polygons[index];
                let a = self.vertices[polygon[0] as usize];
                (1..polygon.len() - 1).any(|i| {
                    triangle_intersects_box(
                        [
                            a,
                            self.vertices[polygon[i] as usize],
                            self.vertices[polygon[i + 1] as usize],
                        ],
                        min,
                        max,
                    )
                })
            })
            .collect())
    }

    /// Assign an area to polygons intersecting the inclusive world-space box.
    /// Returns the number whose area changed.
    pub fn assign_area_in_box(
        &mut self,
        min: Point,
        max: Point,
        area: u8,
    ) -> Result<usize, String> {
        if area >= 32 {
            return Err("Navigation area must be between 0 and 31".into());
        }
        let assignments: Vec<_> = self
            .polygons_in_box(min, max)?
            .into_iter()
            .filter(|&polygon| self.areas[polygon] != area)
            .map(|polygon| (polygon, area))
            .collect();
        self.set_polygon_areas(&assignments)?;
        Ok(assignments.len())
    }

    /// Select polygons by maximum triangle-fan slope, in inclusive degrees from horizontal.
    pub fn polygons_by_slope(
        &self,
        min_degrees: f32,
        max_degrees: f32,
    ) -> Result<BTreeSet<usize>, String> {
        if !min_degrees.is_finite()
            || !max_degrees.is_finite()
            || min_degrees < 0.
            || max_degrees > 90.
            || min_degrees > max_degrees
        {
            return Err("Invalid navigation slope range".into());
        }
        let mut selected = BTreeSet::new();
        for (index, polygon) in self.polygons.iter().enumerate() {
            let a = self.vertices[polygon[0] as usize];
            let mut slope = 0.0f32;
            for i in 1..polygon.len() - 1 {
                let b = self.vertices[polygon[i] as usize];
                let c = self.vertices[polygon[i + 1] as usize];
                let u: Point = std::array::from_fn(|axis| b[axis] - a[axis]);
                let v: Point = std::array::from_fn(|axis| c[axis] - a[axis]);
                let normal = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                slope = slope.max(
                    normal[0]
                        .hypot(normal[2])
                        .atan2(normal[1].abs())
                        .to_degrees(),
                );
            }
            if (min_degrees..=max_degrees).contains(&slope) {
                selected.insert(index);
            }
        }
        Ok(selected)
    }

    /// Assign an area to polygons selected by slope. Returns the number changed.
    pub fn assign_areas_by_slope(
        &mut self,
        min_degrees: f32,
        max_degrees: f32,
        area: u8,
    ) -> Result<usize, String> {
        if area >= 32 {
            return Err("Navigation area must be between 0 and 31".into());
        }
        let assignments: Vec<_> = self
            .polygons_by_slope(min_degrees, max_degrees)?
            .into_iter()
            .filter(|&index| self.areas[index] != area)
            .map(|index| (index, area))
            .collect();
        self.set_polygon_areas(&assignments)?;
        Ok(assignments.len())
    }

    pub fn vertices(&self) -> &[Point] {
        &self.vertices
    }

    /// Build walkable polygons from a heightfield. Blocked cells use sample-grid coordinates.
    pub fn from_heightfield(
        field: &HeightField,
        settings: NavBuildSettings,
        blocked_cells: &BTreeSet<[usize; 2]>,
    ) -> Result<Self, String> {
        let (width, depth, spacing) = field.dimensions();
        let (nx, nz) = (width - 1, depth - 1);
        if !settings.max_slope_degrees.is_finite()
            || !(0.0..90.0).contains(&settings.max_slope_degrees)
            || !settings.agent_radius.is_finite()
            || settings.agent_radius < 0.
            || blocked_cells.iter().any(|&[x, z]| x >= nx || z >= nz)
        {
            return Err("Invalid navigation build settings or blocked cell".into());
        }
        let max_gradient = settings.max_slope_degrees.to_radians().tan();
        let heights = field.heights();
        let mut walkable = vec![true; nx * nz];
        for z in 0..nz {
            for x in 0..nx {
                let a = z * width + x;
                let (h00, h10, h01, h11) = (
                    heights[a],
                    heights[a + 1],
                    heights[a + width],
                    heights[a + width + 1],
                );
                let first = ((h10 - h00) / spacing).hypot((h01 - h00) / spacing);
                let second = ((h11 - h01) / spacing).hypot((h11 - h10) / spacing);
                walkable[z * nx + x] = first <= max_gradient
                    && second <= max_gradient
                    && !blocked_cells.contains(&[x, z]);
            }
        }
        // A summed-area table makes conservative square clearance checks constant time.
        let radius = (settings.agent_radius / spacing)
            .ceil()
            .min(nx.max(nz) as f32) as usize;
        let stride = nx + 1;
        let mut invalid = vec![0usize; stride * (nz + 1)];
        for z in 0..nz {
            for x in 0..nx {
                invalid[(z + 1) * stride + x + 1] = usize::from(!walkable[z * nx + x])
                    + invalid[z * stride + x + 1]
                    + invalid[(z + 1) * stride + x]
                    - invalid[z * stride + x];
            }
        }
        let mut polygons = Vec::new();
        for z in 0..nz {
            for x in 0..nx {
                if x < radius || z < radius || x + radius >= nx || z + radius >= nz {
                    continue;
                }
                let (x0, z0, x1, z1) = (x - radius, z - radius, x + radius + 1, z + radius + 1);
                let count = invalid[z1 * stride + x1] + invalid[z0 * stride + x0]
                    - invalid[z0 * stride + x1]
                    - invalid[z1 * stride + x0];
                if count == 0 {
                    let a = (z * width + x) as u32;
                    // Match the heightfield's diagonal from the upper-right to lower-left sample.
                    polygons.push(vec![a + 1, a + width as u32 + 1, a + width as u32, a]);
                }
            }
        }
        if polygons.is_empty() {
            return Err("No walkable navigation cells".into());
        }
        let vertices = (0..depth)
            .flat_map(|z| (0..width).map(move |x| field.grid_position(x, z)))
            .collect();
        Self::new(vertices, polygons)
    }

    pub fn new(vertices: Vec<Point>, mut polygons: Vec<Vec<u32>>) -> Result<Self, String> {
        if vertices.is_empty()
            || vertices.len() > 1_000_000
            || polygons.is_empty()
            || polygons.len() > 100_000
            || !vertices
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 1e7)
        {
            return Err("Invalid navigation mesh size or vertices".into());
        }
        let mut edges = BTreeMap::<(u32, u32), Vec<(usize, u32, u32)>>::new();
        let mut centers = Vec::with_capacity(polygons.len());
        for (index, polygon) in polygons.iter_mut().enumerate() {
            let unique: BTreeSet<_> = polygon.iter().copied().collect();
            if !(3..=12).contains(&polygon.len())
                || unique.len() != polygon.len()
                || polygon.iter().any(|&v| v as usize >= vertices.len())
            {
                return Err("Invalid navigation polygon indices".into());
            }
            let area = cross(
                vertices[polygon[0] as usize],
                vertices[polygon[1] as usize],
                vertices[polygon[2] as usize],
            );
            if area.abs() < 1e-6 {
                return Err("Degenerate navigation polygon".into());
            }
            if area < 0. {
                polygon.reverse();
            }
            let count = polygon.len();
            for i in 0..count {
                let a = vertices[polygon[i] as usize];
                let b = vertices[polygon[(i + 1) % count] as usize];
                // Every other vertex must lie strictly inside each edge.
                for j in 0..count {
                    if j != i
                        && j != (i + 1) % count
                        && cross(a, b, vertices[polygon[j] as usize]) <= 1e-6
                    {
                        return Err("Navigation polygons must be strictly convex".into());
                    }
                }
                let (a, b) = (polygon[i], polygon[(i + 1) % count]);
                edges
                    .entry((a.min(b), a.max(b)))
                    .or_default()
                    .push((index, a, b));
            }
            centers.push(std::array::from_fn(|axis| {
                polygon
                    .iter()
                    .map(|&v| vertices[v as usize][axis])
                    .sum::<f32>()
                    / count as f32
            }));
        }
        let mut neighbors = vec![Vec::new(); polygons.len()];
        for owners in edges.values() {
            match owners.as_slice() {
                [_] => {}
                &[(a, x, y), (b, u, v)] if x == v && y == u => {
                    neighbors[a].push((b, [x, y]));
                    neighbors[b].push((a, [u, v]));
                }
                _ => return Err("Non-manifold or overlapping navigation edge".into()),
            }
        }
        for list in &mut neighbors {
            list.sort_by_key(|entry| entry.0);
        }
        let index = Self::build_index(&vertices, &polygons).ok();
        Ok(Self {
            vertices,
            areas: vec![0; polygons.len()],
            area_polygons: BTreeMap::new(),
            polygons,
            centers,
            neighbors,
            index,
        })
    }

    fn build_index(vertices: &[Point], polygons: &[Vec<u32>]) -> Result<WorldPartition, String> {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for point in vertices {
            for (axis, component) in [0, 2].into_iter().enumerate() {
                min[axis] = min[axis].min(f64::from(point[component]));
                max[axis] = max[axis].max(f64::from(point[component]));
            }
        }
        let size =
            ((max[0] - min[0]).max(max[1] - min[1]) / (polygons.len() as f64).sqrt()).max(0.01);
        let mut index = WorldPartition::new(size)?;
        for (i, polygon) in polygons.iter().enumerate() {
            let mut min = [f64::INFINITY; 2];
            let mut max = [f64::NEG_INFINITY; 2];
            for &vertex in polygon {
                let point = vertices[vertex as usize];
                for (axis, component) in [0, 2].into_iter().enumerate() {
                    min[axis] = min[axis].min(f64::from(point[component]));
                    max[axis] = max[axis].max(f64::from(point[component]));
                }
            }
            index.insert(i as u64 + 1, PartitionBounds::new(min, max)?)?;
        }
        Ok(index)
    }

    fn candidates(&self, min: [f64; 2], max: [f64; 2]) -> Vec<usize> {
        self.index
            .as_ref()
            .and_then(|index| {
                let bounds = PartitionBounds::new(min, max).ok()?;
                index
                    .query(bounds)
                    .ok()
                    .map(|ids| ids.into_iter().map(|id| id as usize - 1).collect())
            })
            .unwrap_or_else(|| (0..self.polygons.len()).collect())
    }

    fn overlapping(&self, bounds: NavObstacle) -> BTreeSet<usize> {
        let candidates = self.candidates(
            [f64::from(bounds.min[0]), f64::from(bounds.min[2])],
            [f64::from(bounds.max[0]), f64::from(bounds.max[2])],
        );
        let corners = [
            [bounds.min[0], bounds.min[2]],
            [bounds.max[0], bounds.min[2]],
            [bounds.max[0], bounds.max[2]],
            [bounds.min[0], bounds.max[2]],
        ];
        candidates
            .into_iter()
            .filter(|&index| {
                let vertices: Vec<_> = self.polygons[index]
                    .iter()
                    .map(|&i| self.vertices[i as usize])
                    .collect();
                let min_y = vertices.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min);
                let max_y = vertices
                    .iter()
                    .map(|v| v[1])
                    .fold(f32::NEG_INFINITY, f32::max);
                if max_y < bounds.min[1] || min_y > bounds.max[1] {
                    return false;
                }
                // Separating axes from the box and every polygon edge.
                let axes = [[1., 0.], [0., 1.]]
                    .into_iter()
                    .chain((0..vertices.len()).map(|i| {
                        let a = vertices[i];
                        let b = vertices[(i + 1) % vertices.len()];
                        [a[2] - b[2], b[0] - a[0]]
                    }));
                for axis in axes {
                    let project = |p: [f32; 2]| p[0] * axis[0] + p[1] * axis[1];
                    let (mut pmin, mut pmax) = (f32::INFINITY, f32::NEG_INFINITY);
                    for v in &vertices {
                        let d = project([v[0], v[2]]);
                        pmin = pmin.min(d);
                        pmax = pmax.max(d);
                    }
                    let (mut bmin, mut bmax) = (f32::INFINITY, f32::NEG_INFINITY);
                    for corner in corners {
                        let d = project(corner);
                        bmin = bmin.min(d);
                        bmax = bmax.max(d);
                    }
                    if pmax < bmin || bmax < pmin {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    fn project(&self, polygon: usize, point: Point) -> Point {
        let indices = &self.polygons[polygon];
        let a = self.vertices[indices[0] as usize];
        for i in 1..indices.len() - 1 {
            let b = self.vertices[indices[i] as usize];
            let c = self.vertices[indices[i + 1] as usize];
            let area = cross(a, b, c);
            let u = cross(point, b, c) / area;
            let v = cross(a, point, c) / area;
            let w = 1. - u - v;
            if u >= 0. && v >= 0. && w >= 0. {
                return [point[0], u * a[1] + v * b[1] + w * c[1], point[2]];
            }
        }
        let mut best = (f32::INFINITY, a);
        for i in 0..indices.len() {
            let a = self.vertices[indices[i] as usize];
            let b = self.vertices[indices[(i + 1) % indices.len()] as usize];
            let dx = b[0] - a[0];
            let dz = b[2] - a[2];
            let t = (((point[0] - a[0]) * dx + (point[2] - a[2]) * dz) / (dx * dx + dz * dz))
                .clamp(0., 1.);
            let p = std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * t);
            let d = distance(point, p);
            if d < best.0 {
                best = (d, p);
            }
        }
        best.1
    }

    pub fn nearest(
        &self,
        point: Point,
        max_distance: f32,
        blocked: &BTreeSet<usize>,
    ) -> Result<Option<NavPoint>, String> {
        if !point.iter().all(|v| v.is_finite())
            || !max_distance.is_finite()
            || max_distance < 0.
            || blocked.iter().any(|&p| p >= self.polygons.len())
        {
            return Err("Invalid navigation query".into());
        }
        let mut best = None;
        let mut best_distance = max_distance;
        let radius = f64::from(max_distance);
        let x = f64::from(point[0]);
        let z = f64::from(point[2]);
        let candidates = self.candidates([x - radius, z - radius], [x + radius, z + radius]);
        for polygon in candidates {
            if blocked.contains(&polygon) {
                continue;
            }
            let position = self.project(polygon, point);
            let d = distance(point, position);
            if d <= best_distance && (best.is_none() || d < best_distance) {
                best = Some(NavPoint { polygon, position });
                best_distance = d;
            }
        }
        Ok(best)
    }

    fn filtered_blocked<'b>(
        &self,
        blocked: &'b BTreeSet<usize>,
        filter: &NavQueryFilter,
    ) -> Result<Cow<'b, BTreeSet<usize>>, String> {
        filter.validate(self.polygons.len())?;
        Ok(
            if filter.excluded.is_empty() && filter.excluded_areas == 0 {
                Cow::Borrowed(blocked)
            } else {
                let mut result: BTreeSet<_> = blocked.union(&filter.excluded).copied().collect();
                if filter.excluded_areas & 1 != 0 {
                    result.extend(
                        self.areas
                            .iter()
                            .enumerate()
                            .filter_map(|(polygon, &area)| (area == 0).then_some(polygon)),
                    );
                }
                for (&area, polygons) in &self.area_polygons {
                    if filter.excluded_areas & (1u32 << area) != 0 {
                        result.extend(polygons);
                    }
                }
                Cow::Owned(result)
            },
        )
    }

    /// Find polygons within a traversal-cost budget using the same edge costs as paths.
    /// Returns None when the start cannot be snapped to an eligible surface.
    pub fn reachable(
        &self,
        start: Point,
        max_snap: f32,
        max_cost: f32,
        max_polygons: usize,
        blocked: &BTreeSet<usize>,
        filter: &NavQueryFilter,
    ) -> Result<Option<NavReachability>, String> {
        if !max_cost.is_finite() || max_cost < 0. || max_polygons == 0 {
            return Err("Invalid navigation reachability budget".into());
        }
        let blocked = self.filtered_blocked(blocked, filter)?;
        let Some(start) = self.nearest(start, max_snap, &blocked)? else {
            return Ok(None);
        };
        let mut costs = vec![f32::INFINITY; self.polygons.len()];
        let mut open = BinaryHeap::new();
        costs[start.polygon] = 0.;
        open.push(Open {
            polygon: start.polygon,
            cost: 0.,
            score: 0.,
        });
        let mut polygons = Vec::new();
        let mut truncated = false;
        while let Some(current) = open.pop() {
            if current.cost > costs[current.polygon] {
                continue;
            }
            if polygons.len() == max_polygons {
                truncated = true;
                break;
            }
            polygons.push(NavReachable {
                polygon: current.polygon,
                cost: current.cost,
            });
            for &(neighbor, _) in &self.neighbors[current.polygon] {
                if blocked.contains(&neighbor) {
                    continue;
                }
                let cost = current.cost
                    + distance(self.centers[current.polygon], self.centers[neighbor])
                        * filter.traversal_cost(neighbor, self.areas[neighbor]);
                if cost <= max_cost && cost < costs[neighbor] {
                    costs[neighbor] = cost;
                    open.push(Open {
                        polygon: neighbor,
                        cost,
                        score: cost,
                    });
                }
            }
        }
        polygons.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(a.polygon.cmp(&b.polygon)));
        Ok(Some(NavReachability {
            polygons,
            truncated,
        }))
    }

    /// Find a polygon corridor with A* and place waypoints on shared portals.
    pub fn path(
        &self,
        start: Point,
        end: Point,
        max_snap: f32,
        blocked: &BTreeSet<usize>,
    ) -> Result<Option<NavPath>, String> {
        self.path_impl(start, end, max_snap, blocked, None)
    }

    /// Find a path using additional polygon exclusions and traversal costs.
    pub fn path_with_filter(
        &self,
        start: Point,
        end: Point,
        max_snap: f32,
        blocked: &BTreeSet<usize>,
        filter: &NavQueryFilter,
    ) -> Result<Option<NavPath>, String> {
        self.path_impl(start, end, max_snap, blocked, Some(filter))
    }

    fn path_impl(
        &self,
        start: Point,
        end: Point,
        max_snap: f32,
        blocked: &BTreeSet<usize>,
        filter: Option<&NavQueryFilter>,
    ) -> Result<Option<NavPath>, String> {
        let blocked = if let Some(filter) = filter {
            self.filtered_blocked(blocked, filter)?
        } else {
            Cow::Borrowed(blocked)
        };
        let Some(start) = self.nearest(start, max_snap, &blocked)? else {
            return Ok(None);
        };
        let Some(end) = self.nearest(end, max_snap, &blocked)? else {
            return Ok(None);
        };
        let mut costs = vec![f32::INFINITY; self.polygons.len()];
        let mut parents = vec![None; self.polygons.len()];
        let mut open = BinaryHeap::new();
        costs[start.polygon] = 0.;
        open.push(Open {
            polygon: start.polygon,
            cost: 0.,
            score: distance(self.centers[start.polygon], self.centers[end.polygon]),
        });
        while let Some(current) = open.pop() {
            if current.cost > costs[current.polygon] {
                continue;
            }
            if current.polygon == end.polygon {
                let mut polygons = vec![end.polygon];
                while let Some(parent) = parents[*polygons.last().unwrap()] {
                    polygons.push(parent);
                }
                polygons.reverse();
                let portals: Vec<_> = polygons
                    .windows(2)
                    .map(|pair| {
                        let [a, b] = self.neighbors[pair[0]]
                            .iter()
                            .find(|entry| entry.0 == pair[1])
                            .unwrap()
                            .1;
                        // Edges follow the CCW polygon boundary. The end is left when crossing.
                        [self.vertices[b as usize], self.vertices[a as usize]]
                    })
                    .collect();
                let points = funnel(start.position, end.position, &portals);
                return Ok(Some(NavPath { polygons, points }));
            }
            for &(neighbor, _) in &self.neighbors[current.polygon] {
                if blocked.contains(&neighbor) {
                    continue;
                }
                let multiplier =
                    filter.map_or(1., |f| f.traversal_cost(neighbor, self.areas[neighbor]));
                let cost = current.cost
                    + distance(self.centers[current.polygon], self.centers[neighbor]) * multiplier;
                if cost < costs[neighbor] {
                    costs[neighbor] = cost;
                    parents[neighbor] = Some(current.polygon);
                    open.push(Open {
                        polygon: neighbor,
                        cost,
                        score: cost + distance(self.centers[neighbor], self.centers[end.polygon]),
                    });
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> NavMesh {
        let vertices = (0..4)
            .flat_map(|z| (0..4).map(move |x| [x as f32, 0., z as f32]))
            .collect();
        let polygons = (0..3)
            .flat_map(|z| {
                (0..3).map(move |x| {
                    let a = z * 4 + x;
                    vec![a, a + 1, a + 5, a + 4]
                })
            })
            .collect();
        NavMesh::new(vertices, polygons).unwrap()
    }

    #[test]
    fn area_filters_change_routes_and_reachability_and_survive_rebasing() {
        let mut mesh = grid();
        assert_eq!(mesh.polygon_area(4), Some(0));
        mesh.set_polygon_area(4, 7).unwrap();
        assert!(mesh.set_polygon_area(4, 32).is_err());
        assert!(mesh.set_polygon_area(99, 1).is_err());
        assert_eq!(mesh.polygon_area(4), Some(7));
        let start = [0.2, 0., 1.5];
        let end = [2.8, 0., 1.5];
        let blocked = BTreeSet::new();
        let mut filter = NavQueryFilter::default();
        let direct = mesh
            .path_with_filter(start, end, 0.1, &blocked, &filter)
            .unwrap()
            .unwrap();
        assert!(direct.polygons.contains(&4));
        filter.set_area_cost(7, 20.).unwrap();
        let detour = mesh
            .path_with_filter(start, end, 0.1, &blocked, &filter)
            .unwrap()
            .unwrap();
        assert!(!detour.polygons.contains(&4));
        filter.set_area_excluded(7, true).unwrap();
        let reachable = mesh
            .reachable(start, 0.1, 100., 20, &blocked, &filter)
            .unwrap()
            .unwrap();
        assert!(reachable.polygons.iter().all(|p| p.polygon != 4));
        assert!(mesh
            .path_with_filter([1.5, 0., 1.5], end, 0.01, &blocked, &filter)
            .unwrap()
            .is_none());
        assert!(filter.set_area_cost(32, 1.).is_err());
        assert!(filter.set_area_excluded(32, true).is_err());
        let shifted = mesh.shifted_origin([10., 0., -5.]).unwrap();
        assert!(shifted.is_shifted_from(&mesh, [10., 0., -5.]));
        assert_eq!(shifted.polygon_area(4), Some(7));
    }

    #[test]
    fn area_assignments_update_exclusion_index_atomically() {
        let mut mesh = grid();
        mesh.set_polygon_areas(&[(1, 2), (2, 2), (3, 3)]).unwrap();
        assert!(mesh.set_polygon_areas(&[(1, 0), (99, 1)]).is_err());
        assert!(mesh.set_polygon_areas(&[(1, 0), (1, 3)]).is_err());
        let mut filter = NavQueryFilter::default();
        filter.set_area_excluded(2, true).unwrap();
        let blocked = BTreeSet::from([8]);
        assert_eq!(
            *mesh.filtered_blocked(&blocked, &filter).unwrap(),
            BTreeSet::from([1, 2, 8])
        );
        mesh.set_polygon_areas(&[(1, 0), (2, 3)]).unwrap();
        assert_eq!(*mesh.filtered_blocked(&blocked, &filter).unwrap(), blocked);
        filter.set_area_excluded(0, true).unwrap();
        assert_eq!(
            *mesh.filtered_blocked(&BTreeSet::new(), &filter).unwrap(),
            BTreeSet::from([0, 1, 4, 5, 6, 7, 8])
        );
    }

    #[test]
    fn box_area_assignment_is_bounded_and_atomic() {
        let mut mesh = grid();
        let min = [1.2, -0.1, 1.2];
        let max = [1.8, 0.1, 1.8];
        assert_eq!(mesh.assign_area_in_box(min, max, 7).unwrap(), 1);
        assert_eq!(mesh.polygon_area(4), Some(7));
        assert_eq!(mesh.assign_area_in_box(min, max, 7).unwrap(), 0);
        assert_eq!(
            mesh.assign_area_in_box([1.2, 2., 1.2], [1.8, 3., 1.8], 2)
                .unwrap(),
            0
        );
        assert!(mesh.assign_area_in_box(max, min, 2).is_err());
        assert!(mesh.assign_area_in_box(min, max, 32).is_err());
        assert_eq!(mesh.polygon_area(4), Some(7));
    }

    #[test]
    fn slope_area_assignment_preserves_unmatched_polygons() {
        let vertices = vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [2., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [2., 1., 1.],
        ];
        let mut mesh = NavMesh::new(vertices, vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]]).unwrap();
        assert_eq!(mesh.assign_areas_by_slope(40., 50., 3).unwrap(), 1);
        assert_eq!(mesh.polygon_area(0), Some(0));
        assert_eq!(mesh.polygon_area(1), Some(3));
        assert_eq!(mesh.assign_areas_by_slope(0., 1., 2).unwrap(), 1);
        assert!(mesh.assign_areas_by_slope(f32::NAN, 90., 0).is_err());
        assert!(mesh.assign_areas_by_slope(50., 40., 0).is_err());
        assert!(mesh.assign_areas_by_slope(0., 91., 0).is_err());
        assert_eq!(mesh.polygon_area(0), Some(2));
        assert_eq!(mesh.polygon_area(1), Some(3));
    }

    #[test]
    fn box_selection_clips_sloped_surfaces_and_includes_touching_edges() {
        let mesh = NavMesh::new(
            vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [2., 1., 0.],
                [0., 0., 1.],
                [1., 0., 1.],
                [2., 1., 1.],
            ],
            vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]],
        )
        .unwrap();
        assert!(mesh
            .polygons_in_box([1.1, 0.8, 0.3], [1.2, 0.9, 0.4])
            .unwrap()
            .is_empty());
        assert_eq!(
            mesh.polygons_in_box([1.7, 0.7, 0.3], [1.9, 0.9, 0.4])
                .unwrap(),
            BTreeSet::from([1])
        );
        assert_eq!(
            mesh.polygons_in_box([2., 1., 1.], [2., 1., 1.]).unwrap(),
            BTreeSet::from([1])
        );
        assert!(mesh
            .polygons_in_box([f32::NAN, 0., 0.], [1., 1., 1.])
            .is_err());
    }

    #[test]
    #[ignore = "synthetic navigation area filter benchmark"]
    fn benchmark_sparse_area_exclusions() {
        use std::{hint::black_box, time::Instant};
        let field = HeightField::flat(101, 101, 1., 0.).unwrap();
        let mut mesh =
            NavMesh::from_heightfield(&field, Default::default(), &BTreeSet::new()).unwrap();
        for polygon in (0..mesh.areas.len()).step_by(100) {
            mesh.set_polygon_area(polygon, 7).unwrap();
        }
        let mut filter = NavQueryFilter::default();
        filter.set_area_excluded(7, true).unwrap();
        let blocked = BTreeSet::new();
        let baseline = || {
            mesh.areas
                .iter()
                .enumerate()
                .filter_map(|(p, &a)| (a == 7).then_some(p))
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            baseline(),
            *mesh.filtered_blocked(&blocked, &filter).unwrap()
        );
        let start = Instant::now();
        for _ in 0..100 {
            black_box(baseline());
        }
        let scan = start.elapsed();
        let start = Instant::now();
        for _ in 0..100 {
            black_box(mesh.filtered_blocked(&blocked, &filter).unwrap());
        }
        eprintln!(
            "{} polygons, 100 sparse filters: scan {:?}, indexed {:?}",
            mesh.areas.len(),
            scan,
            start.elapsed()
        );
    }

    #[test]
    fn heightfield_build_respects_slope_clearance_and_blocked_cells() {
        let field = HeightField::flat(9, 9, 1., 0.).unwrap();
        let blocked = BTreeSet::from([[3, 3]]);
        let full =
            NavMesh::from_heightfield(&field, NavBuildSettings::default(), &blocked).unwrap();
        assert_eq!(full.polygons.len(), 63);
        let clear = NavMesh::from_heightfield(
            &field,
            NavBuildSettings {
                agent_radius: 1.,
                ..Default::default()
            },
            &blocked,
        )
        .unwrap();
        assert_eq!(clear.polygons.len(), 36 - 9);
        assert!(clear
            .path([-3.5, 0., -3.5], [3.5, 0., 3.5], 0.01, &BTreeSet::new())
            .unwrap()
            .is_none());
        let slope =
            HeightField::new(3, 3, 1., (0..3).flat_map(|_| [0., 2., 4.]).collect()).unwrap();
        assert!(
            NavMesh::from_heightfield(&slope, NavBuildSettings::default(), &BTreeSet::new())
                .is_err()
        );
        assert!(NavMesh::from_heightfield(
            &slope,
            NavBuildSettings {
                max_slope_degrees: 70.,
                agent_radius: 0.
            },
            &BTreeSet::new()
        )
        .is_ok());
        assert!(NavMesh::from_heightfield(
            &field,
            NavBuildSettings::default(),
            &BTreeSet::from([[8, 0]])
        )
        .is_err());
    }

    #[test]
    fn heightfield_projection_uses_the_rendered_triangle_diagonal() {
        let field = HeightField::new(2, 2, 1., vec![0., 0., 0., 1.]).unwrap();
        let nav = NavMesh::from_heightfield(
            &field,
            NavBuildSettings {
                max_slope_degrees: 80.,
                agent_radius: 0.,
            },
            &BTreeSet::new(),
        )
        .unwrap();
        for (x, z) in [(-0.25, -0.25), (0.25, 0.25), (0.1, -0.1)] {
            let (y, _) = field.surface_at(x, z).unwrap();
            let p = nav
                .nearest([x, y, z], 0.001, &BTreeSet::new())
                .unwrap()
                .unwrap();
            assert!((p.position[1] - y).abs() < 1e-5);
        }
    }

    #[test]
    fn reachable_samples_are_area_weighted_and_follow_surface_height() {
        let mesh = NavMesh::new(
            vec![
                [0., 0., 0.],
                [1., 0.5, 0.],
                [4., 2., 0.],
                [0., 0., 1.],
                [1., 0.5, 1.],
                [4., 2., 1.],
            ],
            vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]],
        )
        .unwrap();
        let reachable = mesh
            .reachable(
                [0.5, 0.25, 0.5],
                0.01,
                10.,
                10,
                &BTreeSet::new(),
                &NavQueryFilter::default(),
            )
            .unwrap()
            .unwrap();
        let mut counts = [0; 2];
        for i in 0..1000 {
            let p = mesh
                .sample_reachable(&reachable, [(i as f32 + 0.5) / 1000., 0.36, 0.7])
                .unwrap()
                .unwrap();
            counts[p.polygon] += 1;
            assert!((p.position[1] - p.position[0] * 0.5).abs() < 1e-5);
            assert!(mesh
                .nearest(p.position, 0.001, &BTreeSet::new())
                .unwrap()
                .is_some());
        }
        assert_eq!(counts, [250, 750]);
        assert!(mesh.sample_reachable(&reachable, [1., 0., 0.]).is_err());
        assert!(mesh
            .sample_reachable(&reachable, [f32::NAN, 0., 0.])
            .is_err());
        let mut invalid = reachable.clone();
        invalid.polygons.push(invalid.polygons[0]);
        assert!(mesh.sample_reachable(&invalid, [0.; 3]).is_err());
    }

    #[test]
    fn reachability_respects_costs_limits_and_dynamic_obstacles() {
        let mesh = grid();
        let mut obstacles = NavObstacles::new(&mesh);
        let start = [0.5, 0., 1.5];
        let mut filter = NavQueryFilter::default();
        filter.set_cost(4, 100.).unwrap();
        let reachable = obstacles
            .reachable(start, 0.01, 1., 10, &filter)
            .unwrap()
            .unwrap();
        assert_eq!(
            reachable
                .polygons
                .iter()
                .map(|p| p.polygon)
                .collect::<Vec<_>>(),
            vec![3, 0, 6]
        );
        assert!(!reachable.truncated);
        let limited = obstacles
            .reachable(start, 0.01, 10., 2, &filter)
            .unwrap()
            .unwrap();
        assert_eq!(limited.polygons.len(), 2);
        assert!(limited.truncated);
        obstacles
            .set_box(
                1,
                NavObstacle::new([0.1, -0.1, 0.1], [0.9, 1., 0.9]).unwrap(),
            )
            .unwrap();
        let reachable = obstacles
            .reachable(start, 0.01, 1., 10, &filter)
            .unwrap()
            .unwrap();
        assert_eq!(
            reachable
                .polygons
                .iter()
                .map(|p| p.polygon)
                .collect::<Vec<_>>(),
            vec![3, 6]
        );
        assert!(obstacles
            .reachable(start, 0.01, f32::NAN, 1, &filter)
            .is_err());
        assert!(obstacles.reachable(start, 0.01, 1., 0, &filter).is_err());
        filter.set_excluded(3, true);
        assert!(obstacles
            .reachable(start, 0.01, 1., 10, &filter)
            .unwrap()
            .is_none());
    }

    #[test]
    fn query_filters_prefer_cheaper_routes_and_combine_with_obstacles() {
        let mesh = grid();
        let mut obstacles = NavObstacles::new(&mesh);
        let start = [0.5, 0., 1.5];
        let end = [2.5, 0., 1.5];
        let mut filter = NavQueryFilter::default();
        let direct = obstacles.path(start, end, 0.01).unwrap().unwrap();
        assert!(direct.polygons.contains(&4));
        assert_eq!(
            obstacles
                .path_with_filter(start, end, 0.01, &filter)
                .unwrap(),
            Some(direct)
        );
        filter.set_cost(4, 100.).unwrap();
        let detour = obstacles
            .path_with_filter(start, end, 0.01, &filter)
            .unwrap()
            .unwrap();
        assert!(!detour.polygons.contains(&4));
        filter.set_cost(4, 1.).unwrap();
        filter.set_excluded(4, true);
        obstacles
            .set_box(
                1,
                NavObstacle::new([1.1, -0.1, 0.1], [1.9, 1., 0.9]).unwrap(),
            )
            .unwrap();
        let route = obstacles
            .path_with_filter(start, end, 0.01, &filter)
            .unwrap()
            .unwrap();
        assert!(!route.polygons.contains(&4));
        assert!(!route.polygons.contains(&1));
        filter.set_excluded(7, true);
        assert!(obstacles
            .path_with_filter(start, end, 0.01, &filter)
            .unwrap()
            .is_none());
        filter.set_excluded(99, true);
        assert!(obstacles
            .path_with_filter(start, end, 0.01, &filter)
            .is_err());
        for cost in [f32::NAN, f32::INFINITY, 0.5, 10001.] {
            assert!(filter.set_cost(0, cost).is_err());
        }
    }

    #[test]
    fn path_routes_around_blocked_polygons_and_handles_disconnection() {
        let mesh = grid();
        let blocked = BTreeSet::from([4]);
        let path = mesh
            .path([0.5, 0., 1.5], [2.5, 0., 1.5], 0.01, &blocked)
            .unwrap()
            .unwrap();
        assert_eq!(path.polygons.first(), Some(&3));
        assert_eq!(path.polygons.last(), Some(&5));
        assert!(!path.polygons.contains(&4));
        assert!(path.points.len() >= 3 && path.points.len() <= path.polygons.len() + 1);
        assert!(mesh
            .path(
                [0.5, 0., 1.5],
                [2.5, 0., 1.5],
                0.01,
                &BTreeSet::from([1, 4, 7])
            )
            .unwrap()
            .is_none());
        assert!(mesh
            .nearest([0., 0., 0.], 1., &BTreeSet::from([9]))
            .is_err());
    }

    #[test]
    fn funnel_straightens_open_corridors_and_turns_at_obstacles() {
        let mesh = grid();
        let straight = mesh
            .path([0.2, 0., 0.5], [2.8, 0., 0.5], 0.01, &BTreeSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(straight.points.len(), 2);
        let around = mesh
            .path([0.5, 0., 1.5], [2.5, 0., 1.5], 0.01, &BTreeSet::from([4]))
            .unwrap()
            .unwrap();
        assert_eq!(around.points.len(), 4, "{around:?}");
        assert_eq!(around.points[1][0], 1.);
        assert_eq!(around.points[2][0], 2.);
        assert_eq!(around.points[1][2], around.points[2][2]);
    }

    #[test]
    fn funnel_segments_stay_inside_the_selected_corridor() {
        let mesh = grid();
        for blocked in [
            BTreeSet::new(),
            BTreeSet::from([4]),
            BTreeSet::from([1, 4]),
            BTreeSet::from([3, 4, 7]),
        ] {
            for start in 0..9 {
                for end in 0..9 {
                    if blocked.contains(&start) || blocked.contains(&end) {
                        continue;
                    }
                    let Some(path) = mesh
                        .path(mesh.centers[start], mesh.centers[end], 0.01, &blocked)
                        .unwrap()
                    else {
                        continue;
                    };
                    for segment in path.points.windows(2) {
                        for step in 0..=20 {
                            let t = step as f32 / 20.;
                            let p = std::array::from_fn(|axis| {
                                segment[0][axis] + (segment[1][axis] - segment[0][axis]) * t
                            });
                            assert!(
                                path.polygons
                                    .iter()
                                    .any(|&polygon| distance(p, mesh.project(polygon, p)) < 1e-4),
                                "{path:?}, point {p:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn indexed_nearest_matches_linear_queries() {
        let indexed = grid();
        assert!(indexed.index.is_some());
        let mut linear = indexed.clone();
        linear.index = None;
        for x in -2..8 {
            for z in -2..8 {
                let point = [x as f32 * 0.5, 0.2, z as f32 * 0.5];
                for radius in [0., 0.3, 2.] {
                    let blocked = BTreeSet::from([4]);
                    assert_eq!(
                        indexed.nearest(point, radius, &blocked).unwrap(),
                        linear.nearest(point, radius, &blocked).unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn dynamic_obstacles_overlap_move_and_restore_paths() {
        let mesh = grid();
        let mut obstacles = NavObstacles::new(&mesh);
        let center = NavObstacle::new([1.1, -0.1, 1.1], [1.9, 1., 1.9]).unwrap();
        assert!(obstacles.set_box(1, center).unwrap());
        assert_eq!(obstacles.blocked(), &BTreeSet::from([4]));
        assert!(!obstacles.set_box(1, center).unwrap());
        assert!(obstacles.set_box(2, center).unwrap());
        assert!(obstacles.remove(1).unwrap());
        assert_eq!(obstacles.blocked(), &BTreeSet::from([4]));
        let path = obstacles
            .path([0.5, 0., 1.5], [2.5, 0., 1.5], 0.01)
            .unwrap()
            .unwrap();
        assert!(!path.polygons.contains(&4));
        let above = NavObstacle::new([1.1, 5., 1.1], [1.9, 6., 1.9]).unwrap();
        assert!(obstacles.set_box(2, above).unwrap());
        assert!(obstacles.blocked().is_empty());
        assert!(obstacles
            .path([0.5, 0., 1.5], [2.5, 0., 1.5], 0.01)
            .unwrap()
            .unwrap()
            .polygons
            .contains(&4));
        assert!(obstacles.set_box(0, center).is_err());
        assert!(NavObstacle::new([1., 0., 0.], [0., 1., 1.]).is_err());
        assert_eq!(obstacles.revision(), 4);
    }

    #[test]
    fn projects_onto_sloped_polygons_and_rejects_invalid_topology() {
        let vertices = vec![[0., 0., 0.], [2., 2., 0.], [2., 2., 2.], [0., 0., 2.]];
        let mesh = NavMesh::new(vertices.clone(), vec![vec![0, 1, 2, 3]]).unwrap();
        let p = mesh
            .nearest([1., 1., 1.], 0.01, &BTreeSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(p.position, [1., 1., 1.]);
        assert!(NavMesh::new(vertices.clone(), vec![vec![0, 2, 1, 3]]).is_err());
        assert!(NavMesh::new(vertices, vec![vec![0, 1, 2], vec![0, 1, 2]]).is_err());
    }
}
