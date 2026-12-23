use crate::{NavAgent, NavAgentState, NavObstacles, RouteGoal, WaypointRoute};

/// Follows a waypoint route over a navigation surface, including waypoint waits.
pub struct RouteNavigator<'a> {
    agent: NavAgent<'a>,
    route: WaypointRoute,
    target: Option<[f32; 3]>,
    goal: Option<RouteGoal>,
    paused: bool,
}

impl<'a> RouteNavigator<'a> {
    pub fn new(agent: NavAgent<'a>, route: WaypointRoute) -> Self {
        Self {
            agent,
            route,
            target: None,
            goal: None,
            paused: false,
        }
    }

    pub fn agent(&self) -> &NavAgent<'a> {
        &self.agent
    }
    pub fn goal(&self) -> Option<RouteGoal> {
        self.goal
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Stop movement and freeze waypoint waits until resumed.
    pub fn pause(&mut self) {
        self.paused = true;
        self.agent.stop();
        self.target = None;
    }

    /// Replan toward the current waypoint on the next advance.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Advance movement first, then update the route at the resulting position.
    /// Waypoints should lie on the walkable surface within the route tolerance.
    pub fn advance(
        &mut self,
        seconds: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<NavAgentState, String> {
        if !seconds.is_finite() || seconds < 0. {
            return Err("Invalid route navigation time step".into());
        }
        self.agent.check_mesh(obstacles)?;
        if self.paused {
            return Ok(self.agent.state());
        }
        self.agent.advance(seconds, obstacles)?;
        let goal = self
            .route
            .update(self.agent.position(), f64::from(seconds))?;
        match goal {
            RouteGoal::Move(target) if self.target != Some(target) => {
                self.agent.set_target(target, obstacles)?;
                self.target = Some(target);
            }
            RouteGoal::Move(_) => {}
            RouteGoal::Waiting | RouteGoal::Complete => {
                self.agent.stop();
                self.target = None;
            }
        }
        self.goal = Some(goal);
        Ok(self.agent.state())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NavMesh, RouteMode, Waypoint};

    #[test]
    fn pause_freezes_waits_and_resume_replans() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&obstacles, [1., 0., 1.], 1., 0.1).unwrap();
        let route = WaypointRoute::new(
            vec![
                Waypoint {
                    position: [1., 0., 1.],
                    wait: 2.,
                },
                Waypoint {
                    position: [3., 0., 1.],
                    wait: 0.,
                },
            ],
            RouteMode::Once,
            0.01,
        )
        .unwrap();
        let mut nav = RouteNavigator::new(agent, route);
        nav.advance(0.25, &obstacles).unwrap();
        nav.pause();
        assert!(nav.paused());
        nav.advance(10., &obstacles).unwrap();
        assert_eq!(nav.goal(), Some(RouteGoal::Waiting));
        nav.resume();
        nav.advance(0.25, &obstacles).unwrap();
        assert_eq!(nav.goal(), Some(RouteGoal::Waiting));
        nav.advance(2., &obstacles).unwrap();
        assert_eq!(nav.agent().state(), NavAgentState::Moving);
        nav.pause();
        let position = nav.agent().position();
        nav.advance(5., &obstacles).unwrap();
        assert_eq!(nav.agent().position(), position);
        nav.resume();
        nav.advance(0., &obstacles).unwrap();
        assert_eq!(nav.agent().state(), NavAgentState::Moving);
        assert_eq!(nav.agent().target(), Some([3., 0., 1.]));
    }

    #[test]
    fn follows_route_and_stops_at_completion() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&obstacles, [1., 0., 1.], 2., 0.1).unwrap();
        let route = WaypointRoute::new(
            vec![
                Waypoint {
                    position: [1., 0., 1.],
                    wait: 0.5,
                },
                Waypoint {
                    position: [3., 0., 1.],
                    wait: 0.,
                },
            ],
            RouteMode::Once,
            0.01,
        )
        .unwrap();
        let mut nav = RouteNavigator::new(agent, route);
        nav.advance(0.25, &obstacles).unwrap();
        assert_eq!(nav.goal(), Some(RouteGoal::Waiting));
        for _ in 0..8 {
            nav.advance(0.25, &obstacles).unwrap();
        }
        assert_eq!(nav.goal(), Some(RouteGoal::Complete));
        assert!(nav.advance(f32::NAN, &obstacles).is_err());
    }
}
