#[derive(Clone, Copy, Debug)]
pub struct Waypoint {
    pub position: [f32; 3],
    pub wait: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteMode {
    Once,
    Loop,
    PingPong,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteGoal {
    Move([f32; 3]),
    Waiting,
    Complete,
}

/// Waypoint transitions observed during one update. Indices refer to the authored route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteTransition {
    pub goal: RouteGoal,
    pub arrived: Option<usize>,
    pub departed: Option<usize>,
}

/// Runtime state for resuming the same authored route after a save or stream-out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteCheckpoint {
    pub index: usize,
    pub forward: bool,
    pub wait: f64,
    pub arrived: bool,
    pub complete: bool,
}

#[derive(Clone)]
pub struct WaypointRoute {
    points: Vec<Waypoint>,
    mode: RouteMode,
    index: usize,
    forward: bool,
    wait: f64,
    arrived: bool,
    complete: bool,
    tolerance: f32,
}
impl WaypointRoute {
    /// Copy the authored waypoints into a new local frame, retaining wait and
    /// traversal state. The original route is unchanged on failure.
    pub fn shifted_origin(&self, delta: [f32; 3]) -> Result<Self, String> {
        let mut next = self.clone();
        for point in &mut next.points {
            point.position =
                crate::spatial_origin::shifted_bounded_position(point.position, delta)?;
        }
        Ok(next)
    }

    pub fn checkpoint(&self) -> RouteCheckpoint {
        RouteCheckpoint {
            index: self.index,
            forward: self.forward,
            wait: self.wait,
            arrived: self.arrived,
            complete: self.complete,
        }
    }

    /// Restore state against the same route definition. Invalid state leaves the route untouched.
    pub fn restore(&mut self, state: RouteCheckpoint) -> Result<(), String> {
        if state.index >= self.points.len()
            || !state.wait.is_finite()
            || state.wait < 0.
            || state.wait > self.points[state.index].wait
            || (!state.arrived && state.wait != 0.)
            || (state.complete
                && (self.mode != RouteMode::Once || state.index != self.points.len() - 1))
        {
            return Err("Invalid route checkpoint".into());
        }
        self.index = state.index;
        self.forward = state.forward;
        self.wait = state.wait;
        self.arrived = state.arrived;
        self.complete = state.complete;
        Ok(())
    }

    pub fn new(points: Vec<Waypoint>, mode: RouteMode, tolerance: f32) -> Result<Self, String> {
        if points.is_empty()
            || points.len() > 100_000
            || !tolerance.is_finite()
            || tolerance <= 0.
            || points.iter().any(|p| {
                !p.position.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
                    || !p.wait.is_finite()
                    || p.wait < 0.
            })
        {
            return Err("Invalid waypoint route".into());
        }
        Ok(Self {
            points,
            mode,
            index: 0,
            forward: true,
            wait: 0.,
            arrived: false,
            complete: false,
            tolerance,
        })
    }
    fn next(&mut self) {
        let last = self.points.len() - 1;
        if last == 0 {
            if self.mode == RouteMode::Once {
                self.complete = true;
            }
            return;
        }
        match self.mode {
            RouteMode::Once if self.index == last => self.complete = true,
            RouteMode::Once => self.index += 1,
            RouteMode::Loop => self.index = (self.index + 1) % self.points.len(),
            RouteMode::PingPong => {
                if self.index == last {
                    self.forward = false;
                }
                if self.index == 0 {
                    self.forward = true;
                }
                if self.forward {
                    self.index += 1;
                } else {
                    self.index -= 1;
                }
            }
        }
    }
    /// Update after moving the agent. At most one waypoint is advanced per call.
    pub fn update(&mut self, position: [f32; 3], elapsed: f64) -> Result<RouteGoal, String> {
        Ok(self.update_with_transition(position, elapsed)?.goal)
    }

    pub fn update_with_transition(
        &mut self,
        position: [f32; 3],
        elapsed: f64,
    ) -> Result<RouteTransition, String> {
        if !position.iter().all(|v| v.is_finite()) || !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid waypoint update".into());
        }
        if self.complete {
            return Ok(RouteTransition {
                goal: RouteGoal::Complete,
                arrived: None,
                departed: None,
            });
        }
        let mut arrived = None;
        let mut departed = None;
        let point = self.points[self.index];
        let distance = (0..3)
            .map(|i| (point.position[i] - position[i]).powi(2))
            .sum::<f32>()
            .sqrt();
        if !self.arrived && distance <= self.tolerance {
            self.arrived = true;
            self.wait = point.wait;
            arrived = Some(self.index);
        }
        if self.arrived {
            self.wait = (self.wait - elapsed).max(0.);
            if self.wait > 0. {
                return Ok(RouteTransition {
                    goal: RouteGoal::Waiting,
                    arrived,
                    departed,
                });
            }
            departed = Some(self.index);
            self.next();
            self.arrived = false;
        }
        let goal = if self.complete {
            RouteGoal::Complete
        } else {
            RouteGoal::Move(self.points[self.index].position)
        };
        Ok(RouteTransition {
            goal,
            arrived,
            departed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transitions_report_arrival_once_and_departure_after_wait() {
        let mut route = WaypointRoute::new(
            vec![
                Waypoint {
                    position: [0.; 3],
                    wait: 1.,
                },
                Waypoint {
                    position: [1., 0., 0.],
                    wait: 0.,
                },
            ],
            RouteMode::Once,
            0.1,
        )
        .unwrap();
        let first = route.update_with_transition([0.; 3], 0.25).unwrap();
        assert_eq!(
            (first.goal, first.arrived, first.departed),
            (RouteGoal::Waiting, Some(0), None)
        );
        let second = route.update_with_transition([0.; 3], 0.75).unwrap();
        assert_eq!((second.arrived, second.departed), (None, Some(0)));
        let last = route.update_with_transition([1., 0., 0.], 0.).unwrap();
        assert_eq!(
            (last.goal, last.arrived, last.departed),
            (RouteGoal::Complete, Some(1), Some(1))
        );
        assert_eq!(
            route
                .update_with_transition([1., 0., 0.], 1.)
                .unwrap()
                .arrived,
            None
        );
    }
    #[test]
    fn checkpoints_resume_waits_and_reject_invalid_state() {
        let points = vec![
            Waypoint {
                position: [0.; 3],
                wait: 2.,
            },
            Waypoint {
                position: [1., 0., 0.],
                wait: 0.,
            },
        ];
        let mut route = WaypointRoute::new(points, RouteMode::Once, 0.1).unwrap();
        route.update([0.; 3], 0.5).unwrap();
        let saved = route.checkpoint();
        route.update([0.; 3], 2.).unwrap();
        route.restore(saved).unwrap();
        assert_eq!(route.update([0.; 3], 1.).unwrap(), RouteGoal::Waiting);
        let before = route.checkpoint();
        assert!(route
            .restore(RouteCheckpoint {
                index: 99,
                ..before
            })
            .is_err());
        assert_eq!(route.checkpoint(), before);
        assert_eq!(
            route.update([0.; 3], 0.5).unwrap(),
            RouteGoal::Move([1., 0., 0.])
        );
    }
    #[test]
    fn ping_pong_waits_and_reverses() {
        let points = (0..3)
            .map(|i| Waypoint {
                position: [i as f32, 0., 0.],
                wait: 1.,
            })
            .collect();
        let mut route = WaypointRoute::new(points, RouteMode::PingPong, 0.1).unwrap();
        assert_eq!(route.update([0.; 3], 0.5).unwrap(), RouteGoal::Waiting);
        assert_eq!(
            route.update([0.; 3], 0.5).unwrap(),
            RouteGoal::Move([1., 0., 0.])
        );
        route.update([1., 0., 0.], 1.).unwrap();
        assert_eq!(
            route.update([2., 0., 0.], 1.).unwrap(),
            RouteGoal::Move([1., 0., 0.])
        );
    }
}
