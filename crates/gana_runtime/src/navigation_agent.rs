use super::{cross, NavMesh, NavObstacles, NavPath, NavQueryFilter, Point};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAgentState {
    Idle,
    Moving,
    Arrived,
    Blocked,
}

/// A surface-following agent that replans when navigation obstacles change.
pub struct NavAgent<'a> {
    mesh: &'a NavMesh,
    obstacles_id: Arc<()>,
    position: Point,
    speed: f32,
    max_snap: f32,
    filter: NavQueryFilter,
    target: Option<Point>,
    path: Option<NavPath>,
    corridor: BTreeSet<usize>,
    next: usize,
    revision: u64,
    state: NavAgentState,
}

impl<'a> NavAgent<'a> {
    /// Copy live movement into a matching shifted obstacle set. The old agent
    /// remains usable in its original frame until the caller switches frames.
    pub fn rebind_shifted<'b>(
        &self,
        old: &NavObstacles<'_>,
        new: &NavObstacles<'b>,
        delta: Point,
    ) -> Result<NavAgent<'b>, String> {
        old.check_shifted(new, delta)?;
        self.rebind_shifted_checked(old, new, delta)
    }

    pub(crate) fn rebind_shifted_checked<'b>(
        &self,
        old: &NavObstacles<'_>,
        new: &NavObstacles<'b>,
        delta: Point,
    ) -> Result<NavAgent<'b>, String> {
        self.check_mesh(old)?;
        let shift = |p| crate::spatial_origin::shifted_position(p, delta);
        let path = self
            .path
            .as_ref()
            .map(|path| {
                Ok::<_, String>(NavPath {
                    polygons: path.polygons.clone(),
                    points: path
                        .points
                        .iter()
                        .copied()
                        .map(shift)
                        .collect::<Result<_, _>>()?,
                })
            })
            .transpose()?;
        Ok(NavAgent {
            mesh: new.mesh,
            obstacles_id: Arc::clone(&new.identity),
            position: shift(self.position)?,
            speed: self.speed,
            max_snap: self.max_snap,
            filter: self.filter.clone(),
            target: self.target.map(shift).transpose()?,
            path,
            corridor: self.corridor.clone(),
            next: self.next,
            revision: self.revision,
            state: self.state,
        })
    }

    pub fn new(
        obstacles: &NavObstacles<'a>,
        position: Point,
        speed: f32,
        max_snap: f32,
    ) -> Result<Self, String> {
        if !speed.is_finite() || speed <= 0. || !max_snap.is_finite() || max_snap < 0. {
            return Err("Invalid navigation agent settings".into());
        }
        let point = obstacles
            .mesh
            .nearest(position, max_snap, obstacles.blocked())?
            .ok_or("Agent is outside the walkable surface")?;
        Ok(Self {
            mesh: obstacles.mesh,
            obstacles_id: Arc::clone(&obstacles.identity),
            position: point.position,
            speed,
            max_snap,
            filter: NavQueryFilter::default(),
            target: None,
            path: None,
            corridor: BTreeSet::new(),
            next: 0,
            revision: obstacles.revision(),
            state: NavAgentState::Idle,
        })
    }

    pub fn position(&self) -> Point {
        self.position
    }
    pub fn state(&self) -> NavAgentState {
        self.state
    }
    pub fn path(&self) -> Option<&NavPath> {
        self.path.as_ref()
    }
    pub fn target(&self) -> Option<Point> {
        self.target
    }

    pub fn filter(&self) -> &NavQueryFilter {
        &self.filter
    }

    /// Apply a per-agent filter and immediately replan any active target.
    pub fn set_filter(
        &mut self,
        filter: NavQueryFilter,
        obstacles: &NavObstacles<'_>,
    ) -> Result<bool, String> {
        self.check_mesh(obstacles)?;
        filter.validate(self.mesh.polygons.len())?;
        if self.filter == filter {
            return Ok(false);
        }
        let previous = std::mem::replace(&mut self.filter, filter);
        if let Err(error) = self.replan(obstacles) {
            self.filter = previous;
            return Err(error);
        }
        Ok(true)
    }

    pub fn set_speed(&mut self, speed: f32) -> Result<(), String> {
        if !speed.is_finite() || speed <= 0. {
            return Err("Invalid navigation speed".into());
        }
        self.speed = speed;
        Ok(())
    }

    /// Remaining distance along the current path, measured in world space.
    pub fn remaining_distance(&self) -> Option<f32> {
        let path = self.path.as_ref()?;
        let mut previous = self.position;
        let mut distance = 0.;
        for &point in path.points.iter().skip(self.next) {
            distance += (point[0] - previous[0])
                .hypot(point[1] - previous[1])
                .hypot(point[2] - previous[2]);
            previous = point;
        }
        Some(distance)
    }

    pub(crate) fn check_mesh(&self, obstacles: &NavObstacles<'_>) -> Result<(), String> {
        if !std::ptr::eq(self.mesh, obstacles.mesh)
            || !Arc::ptr_eq(&self.obstacles_id, &obstacles.identity)
        {
            return Err("Navigation agent belongs to another obstacle set".into());
        }
        Ok(())
    }

    fn replan(&mut self, obstacles: &NavObstacles<'_>) -> Result<(), String> {
        self.check_mesh(obstacles)?;
        let path = if let Some(target) = self.target {
            obstacles.path_with_filter(self.position, target, self.max_snap, &self.filter)?
        } else {
            None
        };
        self.next = 1;
        self.state = if self.target.is_none() {
            NavAgentState::Idle
        } else if path.is_some() {
            NavAgentState::Moving
        } else {
            NavAgentState::Blocked
        };
        self.corridor = path.as_ref().map_or_else(BTreeSet::new, |path| {
            path.polygons.iter().copied().collect()
        });
        self.path = path;
        self.revision = obstacles.revision();
        Ok(())
    }

    pub fn set_target(
        &mut self,
        target: Point,
        obstacles: &NavObstacles<'_>,
    ) -> Result<NavAgentState, String> {
        self.check_mesh(obstacles)?;
        if !target.iter().all(|v| v.is_finite()) {
            return Err("Invalid navigation target".into());
        }
        let previous = self.target.replace(target);
        if let Err(error) = self.replan(obstacles) {
            self.target = previous;
            return Err(error);
        }
        Ok(self.state)
    }

    /// Replan only after the tracked target moves beyond the given world-space distance.
    /// The comparison is against the last planned target, so small moves accumulate.
    pub fn set_target_if_moved(
        &mut self,
        target: Point,
        threshold: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<bool, String> {
        self.check_mesh(obstacles)?;
        if !threshold.is_finite() || threshold < 0. || !target.iter().all(|v| v.is_finite()) {
            return Err("Invalid tracked navigation target".into());
        }
        let moved = self.target.is_none_or(|previous| {
            let delta =
                std::array::from_fn::<_, 3, _>(|i| f64::from(target[i]) - f64::from(previous[i]));
            delta[0].hypot(delta[1]).hypot(delta[2]) > f64::from(threshold)
        });
        if moved || self.revision != obstacles.revision() {
            self.set_target(target, obstacles)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn stop(&mut self) {
        self.target = None;
        self.path = None;
        self.corridor.clear();
        self.state = NavAgentState::Idle;
    }

    pub(super) fn preferred_velocity(
        &mut self,
        seconds: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<[f32; 2], String> {
        self.check_mesh(obstacles)?;
        if self.revision != obstacles.revision()
            && self.target.is_some()
            && self.state != NavAgentState::Arrived
        {
            self.replan(obstacles)?;
        }
        if self.state != NavAgentState::Moving || seconds <= 0. {
            return Ok([0.; 2]);
        }
        let path = self.path.as_ref().ok_or("Navigation agent has no path")?;
        while self.next < path.points.len() {
            let target = path.points[self.next];
            let delta = [target[0] - self.position[0], target[2] - self.position[2]];
            let distance = delta[0].hypot(delta[1]);
            if distance > 1e-5 {
                let speed = self.speed.min(distance / seconds);
                return Ok([delta[0] / distance * speed, delta[1] / distance * speed]);
            }
            self.next += 1;
        }
        self.state = NavAgentState::Arrived;
        Ok([0.; 2])
    }

    pub(super) fn steer(&mut self, velocity: [f32; 2], seconds: f32) -> Result<bool, String> {
        if self.state != NavAgentState::Moving {
            return Ok(false);
        }
        let end = [
            self.position[0] + velocity[0] * seconds,
            self.position[1],
            self.position[2] + velocity[1] * seconds,
        ];
        if !end.iter().all(|v| v.is_finite()) {
            return Err("Navigation movement overflowed".into());
        }
        let min = [
            f64::from(self.position[0].min(end[0])),
            f64::from(self.position[2].min(end[2])),
        ];
        let max = [
            f64::from(self.position[0].max(end[0])),
            f64::from(self.position[2].max(end[2])),
        ];
        let mut intervals = Vec::new();
        let mut surface = None;
        let mut error = f32::INFINITY;
        for polygon in self.mesh.candidates(min, max) {
            if !self.corridor.contains(&polygon) {
                continue;
            }
            let indices = &self.mesh.polygons[polygon];
            let (mut low, mut high) = (0f32, 1f32);
            for i in 0..indices.len() {
                let a = self.mesh.vertices[indices[i] as usize];
                let b = self.mesh.vertices[indices[(i + 1) % indices.len()] as usize];
                let start = cross(a, b, self.position);
                let delta = cross(a, b, end) - start;
                if delta.abs() < 1e-8 {
                    if start < -1e-5 {
                        high = -1.;
                        break;
                    }
                } else {
                    let t = (-1e-5 - start) / delta;
                    if delta > 0. {
                        low = low.max(t);
                    } else {
                        high = high.min(t);
                    }
                }
            }
            if low <= high {
                intervals.push((low, high));
            }
            let p = self.mesh.project(polygon, end);
            if (p[0] - end[0]).hypot(p[2] - end[2]) <= 1e-4 {
                let d = (p[1] - self.position[1]).abs();
                if d < error {
                    surface = Some(p);
                    error = d;
                }
            }
        }
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut covered = 0f32;
        for (low, high) in intervals {
            if low > covered + 1e-4 {
                break;
            }
            covered = covered.max(high);
        }
        if covered < 1. - 1e-4 || surface.is_none() {
            return Ok(false);
        }
        self.position = surface.unwrap();
        Ok(true)
    }

    /// Move at horizontal units per second and sample the corridor surface for height.
    pub fn advance(
        &mut self,
        seconds: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<NavAgentState, String> {
        self.check_mesh(obstacles)?;
        if !seconds.is_finite() || seconds < 0. {
            return Err("Invalid navigation time step".into());
        }
        if self.revision != obstacles.revision()
            && self.target.is_some()
            && self.state != NavAgentState::Arrived
        {
            self.replan(obstacles)?;
        }
        if self.state != NavAgentState::Moving {
            return Ok(self.state);
        }
        let Some(path) = &self.path else {
            return Err("Navigation agent has no path".into());
        };
        let mut remaining = self.speed * seconds;
        if !remaining.is_finite() {
            return Err("Navigation movement overflowed".into());
        }
        let mut position = self.position;
        let mut next = self.next;
        while next < path.points.len() {
            let target = path.points[next];
            let dx = target[0] - position[0];
            let dz = target[2] - position[2];
            let distance = dx.hypot(dz);
            if distance <= 1e-5 || remaining >= distance {
                position = target;
                remaining = (remaining - distance).max(0.);
                next += 1;
            } else {
                if remaining > 0. {
                    let t = remaining / distance;
                    let sample = [
                        position[0] + dx * t,
                        position[1] + (target[1] - position[1]) * t,
                        position[2] + dz * t,
                    ];
                    let mut best = None;
                    let mut height_error = f32::INFINITY;
                    let x = f64::from(sample[0]);
                    let z = f64::from(sample[2]);
                    for polygon in self
                        .mesh
                        .candidates([x - 0.001, z - 0.001], [x + 0.001, z + 0.001])
                    {
                        if !self.corridor.contains(&polygon) {
                            continue;
                        }
                        let p = self.mesh.project(polygon, sample);
                        if (p[0] - sample[0]).hypot(p[2] - sample[2]) <= 1e-3 {
                            let error = (p[1] - sample[1]).abs();
                            if error < height_error {
                                best = Some(p);
                                height_error = error;
                            }
                        }
                    }
                    position = best.ok_or("Navigation movement left its corridor")?;
                }
                break;
            }
        }
        self.position = position;
        self.next = next;
        if next >= path.points.len() {
            self.state = NavAgentState::Arrived;
        }
        Ok(self.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NavBuildSettings, NavObstacle};
    use gana_core::HeightField;

    #[test]
    fn shifted_agents_preserve_routes_and_reject_unrelated_obstacles() {
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
            .unwrap();
        let mut old = NavObstacles::new(&mesh);
        old.set_box(
            1,
            NavObstacle::new([-1.9, -0.5, -1.9], [-1.1, 1., -1.1]).unwrap(),
        )
        .unwrap();
        let mut agent = NavAgent::new(&old, [-1., 0., 0.5], 1., 0.01).unwrap();
        agent.set_target([1., 0., 0.5], &old).unwrap();
        agent.advance(0.25, &old).unwrap();
        let delta = [100., 0., -50.];
        let shifted_mesh = mesh.shifted_origin(delta).unwrap();
        let mut shifted = old.rebind_shifted(&shifted_mesh, delta).unwrap();
        let mut copy = agent.rebind_shifted(&old, &shifted, delta).unwrap();
        assert_eq!(copy.target(), Some([-99., 0., 50.5]));
        agent.advance(0.5, &old).unwrap();
        copy.advance(0.5, &shifted).unwrap();
        assert_eq!(
            copy.position(),
            crate::spatial_origin::shifted_position(agent.position(), delta).unwrap()
        );
        shifted.remove(1).unwrap();
        assert!(agent.rebind_shifted(&old, &shifted, delta).is_err());
        assert!(mesh.shifted_origin([f32::NAN, 0., 0.]).is_err());
        assert!(old.rebind_shifted(&mesh, delta).is_err());
    }

    #[test]
    fn agent_filters_replan_and_reject_invalid_changes_atomically() {
        let field = HeightField::flat(4, 4, 1., 0.).unwrap();
        let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
            .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut agent = NavAgent::new(&obstacles, [-1., 0., 0.], 1., 0.01).unwrap();
        agent.set_target([1., 0., 0.], &obstacles).unwrap();
        let center = *agent.path().unwrap().polygons.iter().nth(1).unwrap();
        let mut filter = NavQueryFilter::default();
        filter.set_excluded(center, true);
        assert!(agent.set_filter(filter.clone(), &obstacles).unwrap());
        assert!(!agent.path().unwrap().polygons.contains(&center));
        assert!(!agent.set_filter(filter.clone(), &obstacles).unwrap());
        let mut invalid = filter.clone();
        invalid.set_excluded(usize::MAX, true);
        assert!(agent.set_filter(invalid, &obstacles).is_err());
        assert_eq!(agent.filter(), &filter);
        assert_eq!(agent.target(), Some([1., 0., 0.]));
        agent
            .set_filter(NavQueryFilter::default(), &obstacles)
            .unwrap();
        assert_eq!(
            agent.advance(10., &obstacles).unwrap(),
            NavAgentState::Arrived
        );
    }

    #[test]
    fn tracked_targets_accumulate_small_moves_and_validate_inputs() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut agent = NavAgent::new(&obstacles, [1., 0., 1.], 1., 0.1).unwrap();
        assert!(agent
            .set_target_if_moved([3., 0., 1.], 0.2, &obstacles)
            .unwrap());
        assert!(!agent
            .set_target_if_moved([3.1, 0., 1.], 0.2, &obstacles)
            .unwrap());
        assert!(agent
            .set_target_if_moved([3.3, 0., 1.], 0.2, &obstacles)
            .unwrap());
        assert_eq!(agent.target(), Some([3.3, 0., 1.]));
        assert!(agent
            .set_target_if_moved([f32::NAN, 0., 0.], 0.2, &obstacles)
            .is_err());
        assert!(agent
            .set_target_if_moved([2., 0., 1.], -1., &obstacles)
            .is_err());
        assert_eq!(agent.target(), Some([3.3, 0., 1.]));
    }

    #[test]
    fn agents_replan_when_obstacles_block_and_release_a_route() {
        let field = HeightField::flat(5, 5, 1., 0.).unwrap();
        let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
            .unwrap();
        let mut obstacles = NavObstacles::new(&mesh);
        let mut agent = NavAgent::new(&obstacles, [-1.5, 0., 0.5], 1., 0.01).unwrap();
        assert_eq!(
            agent.set_target([1.5, 0., 0.5], &obstacles).unwrap(),
            NavAgentState::Moving
        );
        agent.advance(0.25, &obstacles).unwrap();
        obstacles
            .set_box(
                1,
                NavObstacle::new([-0.9, -1., -1.9], [-0.1, 1., 1.9]).unwrap(),
            )
            .unwrap();
        assert_eq!(
            agent.advance(0.1, &obstacles).unwrap(),
            NavAgentState::Blocked
        );
        obstacles.remove(1).unwrap();
        assert_eq!(
            agent.advance(0.1, &obstacles).unwrap(),
            NavAgentState::Moving
        );
        assert_eq!(
            agent.advance(10., &obstacles).unwrap(),
            NavAgentState::Arrived
        );
        assert_eq!(agent.position(), [1.5, 0., 0.5]);
        assert!(agent.advance(f32::NAN, &obstacles).is_err());
        let other = NavObstacles::new(&mesh);
        assert!(agent.advance(0.1, &other).is_err());
    }

    #[test]
    fn movement_samples_the_terrain_surface_between_waypoints() {
        let field = HeightField::new(2, 2, 1., vec![0., 0., 0., 1.]).unwrap();
        let mesh = NavMesh::from_heightfield(
            &field,
            NavBuildSettings {
                max_slope_degrees: 80.,
                agent_radius: 0.,
            },
            &BTreeSet::new(),
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut agent = NavAgent::new(&obstacles, [-0.4, 0., -0.4], 1., 0.01).unwrap();
        agent.set_target([0.4, 0.8, 0.4], &obstacles).unwrap();
        agent.advance(0.8, &obstacles).unwrap();
        let [x, y, z] = agent.position();
        let (surface, _) = field.surface_at(x, z).unwrap();
        assert!((y - surface).abs() < 1e-5);
    }

    #[test]
    fn speed_changes_preserve_path_and_report_remaining_distance() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut agent = NavAgent::new(&obstacles, [1., 0., 1.], 1., 0.1).unwrap();
        agent.set_target([3., 0., 1.], &obstacles).unwrap();
        assert_eq!(agent.remaining_distance(), Some(2.));
        agent.set_speed(2.).unwrap();
        assert!(agent.set_speed(f32::NAN).is_err());
        agent.advance(0.5, &obstacles).unwrap();
        assert_eq!(agent.remaining_distance(), Some(1.));
        agent.stop();
        assert_eq!(agent.remaining_distance(), None);
    }
}
