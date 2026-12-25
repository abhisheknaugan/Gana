use crate::{NavAgent, NavAgentState, NavObstacles, RouteGoal, RouteTransition, WaypointRoute};

/// Follows a waypoint route over a navigation surface, including waypoint waits.
pub struct RouteNavigator<'a> {
    agent: NavAgent<'a>,
    route: WaypointRoute,
    target: Option<[f32; 3]>,
    goal: Option<RouteGoal>,
    paused: bool,
}

impl<'a> RouteNavigator<'a> {
    /// Copy the live route and agent into a matching shifted navigation frame.
    pub fn rebind_shifted<'b>(
        &self,
        old: &NavObstacles<'_>,
        new: &NavObstacles<'b>,
        delta: [f32; 3],
    ) -> Result<RouteNavigator<'b>, String> {
        let agent = self.agent.rebind_shifted(old, new, delta)?;
        let shift = |p| crate::spatial_origin::shifted_bounded_position(p, delta);
        let goal = self
            .goal
            .map(|goal| match goal {
                RouteGoal::Move(p) => shift(p).map(RouteGoal::Move),
                other => Ok(other),
            })
            .transpose()?;
        Ok(RouteNavigator {
            agent,
            route: self.route.shifted_origin(delta)?,
            target: self.target.map(shift).transpose()?,
            goal,
            paused: self.paused,
        })
    }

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
        Ok(self.advance_with_transition(seconds, obstacles)?.0)
    }

    /// Advance navigation and report waypoint transitions. Paused updates emit none.
    pub fn advance_with_transition(
        &mut self,
        seconds: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<(NavAgentState, Option<RouteTransition>), String> {
        if !seconds.is_finite() || seconds < 0. {
            return Err("Invalid route navigation time step".into());
        }
        self.agent.check_mesh(obstacles)?;
        if self.paused {
            return Ok((self.agent.state(), None));
        }
        self.agent.advance(seconds, obstacles)?;
        let transition = self
            .route
            .update_with_transition(self.agent.position(), f64::from(seconds))?;
        let goal = transition.goal;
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
        Ok((self.agent.state(), Some(transition)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NavMesh, RouteMode, Waypoint};

    #[test]
    fn shifted_route_preserves_waits_and_targets() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let old = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&old, [1., 0., 1.], 1., 0.1).unwrap();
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
        nav.advance(0.5, &old).unwrap();
        nav.pause();
        let delta = [64., 0., 32.];
        let shifted_mesh = mesh.shifted_origin(delta).unwrap();
        let shifted = old.rebind_shifted(&shifted_mesh, delta).unwrap();
        let mut copy = nav.rebind_shifted(&old, &shifted, delta).unwrap();
        assert!(copy.paused());
        copy.advance(10., &shifted).unwrap();
        copy.resume();
        copy.advance(0.5, &shifted).unwrap();
        assert_eq!(copy.goal(), Some(RouteGoal::Waiting));
        copy.advance(2., &shifted).unwrap();
        assert_eq!(copy.agent().target(), Some([-61., 0., -31.]));
        assert!(nav.rebind_shifted(&old, &shifted, [0.; 3]).is_err());
    }

    #[test]
    fn navigator_reports_waypoints_and_suppresses_paused_events() {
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
                    wait: 0.,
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
        let (_, first) = nav.advance_with_transition(0., &obstacles).unwrap();
        assert_eq!(first.unwrap().arrived, Some(0));
        nav.pause();
        assert!(nav
            .advance_with_transition(10., &obstacles)
            .unwrap()
            .1
            .is_none());
        nav.resume();
        nav.advance_with_transition(0., &obstacles).unwrap();
        let (state, last) = nav.advance_with_transition(3., &obstacles).unwrap();
        assert_eq!(state, NavAgentState::Idle);
        assert_eq!(last.unwrap().arrived, Some(1));
        assert_eq!(nav.goal(), Some(RouteGoal::Complete));
    }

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
