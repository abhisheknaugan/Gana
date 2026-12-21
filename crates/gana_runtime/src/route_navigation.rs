use crate::{NavAgent, NavAgentState, NavObstacles, RouteGoal, WaypointRoute};

/// Follows a waypoint route over a navigation surface, including waypoint waits.
pub struct RouteNavigator<'a> {
    agent: NavAgent<'a>,
    route: WaypointRoute,
    target: Option<[f32; 3]>,
    goal: Option<RouteGoal>,
}

impl<'a> RouteNavigator<'a> {
    pub fn new(agent: NavAgent<'a>, route: WaypointRoute) -> Self {
        Self {
            agent,
            route,
            target: None,
            goal: None,
        }
    }

    pub fn agent(&self) -> &NavAgent<'a> {
        &self.agent
    }
    pub fn goal(&self) -> Option<RouteGoal> {
        self.goal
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
