use gana_core::{PartitionBounds, WorldPartition};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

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

/// A connected mesh of convex, Y-up walkable polygons.
#[derive(Clone, Debug)]
pub struct NavMesh {
    vertices: Vec<Point>,
    polygons: Vec<Vec<u32>>,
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
        let candidates = self
            .index
            .as_ref()
            .and_then(|index| {
                let radius = f64::from(max_distance);
                let x = f64::from(point[0]);
                let z = f64::from(point[2]);
                let bounds =
                    PartitionBounds::new([x - radius, z - radius], [x + radius, z + radius])
                        .ok()?;
                index.query(bounds).ok().map(|ids| {
                    ids.into_iter()
                        .map(|id| id as usize - 1)
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_else(|| (0..self.polygons.len()).collect());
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

    /// Find a polygon corridor with A* and place waypoints on shared portals.
    pub fn path(
        &self,
        start: Point,
        end: Point,
        max_snap: f32,
        blocked: &BTreeSet<usize>,
    ) -> Result<Option<NavPath>, String> {
        let Some(start) = self.nearest(start, max_snap, blocked)? else {
            return Ok(None);
        };
        let Some(end) = self.nearest(end, max_snap, blocked)? else {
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
                let cost =
                    current.cost + distance(self.centers[current.polygon], self.centers[neighbor]);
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
