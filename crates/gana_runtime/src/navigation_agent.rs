use super::{NavMesh, NavObstacles, NavPath, Point};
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
    target: Option<Point>,
    path: Option<NavPath>,
    corridor: BTreeSet<usize>,
    next: usize,
    revision: u64,
    state: NavAgentState,
}

impl<'a> NavAgent<'a> {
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

    fn check_mesh(&self, obstacles: &NavObstacles<'_>) -> Result<(), String> {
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
            obstacles.path(self.position, target, self.max_snap)?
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
        self.target = Some(target);
        self.replan(obstacles)?;
        Ok(self.state)
    }

    pub fn stop(&mut self) {
        self.target = None;
        self.path = None;
        self.corridor.clear();
        self.state = NavAgentState::Idle;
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
}
