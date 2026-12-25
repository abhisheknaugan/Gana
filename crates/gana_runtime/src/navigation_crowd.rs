use super::{NavAgent, NavObstacles, NavQueryFilter, Point};
use std::collections::BTreeMap;
use std::sync::Arc;

struct Member<'a> {
    agent: NavAgent<'a>,
    radius: f32,
}

#[derive(Clone, Copy)]
struct Sample {
    position: [f32; 2],
    height: f32,
    velocity: [f32; 2],
    radius: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdStep {
    pub moved: usize,
    pub constrained: usize,
}

/// Predictive local steering for agents on a single navigation mesh.
pub struct NavCrowd<'a> {
    agents: BTreeMap<u64, Member<'a>>,
    obstacles_id: Arc<()>,
    horizon: f32,
}

impl<'a> NavCrowd<'a> {
    /// Rebind every member to a shifted mesh while preserving movement state.
    pub fn rebind_shifted<'b>(
        &self,
        old: &NavObstacles<'_>,
        new: &NavObstacles<'b>,
        delta: Point,
    ) -> Result<NavCrowd<'b>, String> {
        self.check(old)?;
        old.check_shifted(new, delta)?;
        let mut agents = BTreeMap::new();
        for (&id, member) in &self.agents {
            agents.insert(
                id,
                Member {
                    agent: member.agent.rebind_shifted_checked(old, new, delta)?,
                    radius: member.radius,
                },
            );
        }
        Ok(NavCrowd {
            agents,
            obstacles_id: Arc::clone(&new.identity),
            horizon: self.horizon,
        })
    }

    pub fn new(obstacles: &NavObstacles<'a>, horizon: f32) -> Result<Self, String> {
        if !horizon.is_finite() || !(0.1..=10.).contains(&horizon) {
            return Err("Invalid crowd prediction horizon".into());
        }
        Ok(Self {
            agents: BTreeMap::new(),
            obstacles_id: Arc::clone(&obstacles.identity),
            horizon,
        })
    }

    fn check(&self, obstacles: &NavObstacles<'_>) -> Result<(), String> {
        if !Arc::ptr_eq(&self.obstacles_id, &obstacles.identity) {
            return Err("Crowd belongs to another obstacle set".into());
        }
        Ok(())
    }

    pub fn insert(
        &mut self,
        id: u64,
        position: Point,
        speed: f32,
        radius: f32,
        max_snap: f32,
        obstacles: &NavObstacles<'a>,
    ) -> Result<(), String> {
        self.check(obstacles)?;
        if id == 0
            || self.agents.contains_key(&id)
            || self.agents.len() >= 10_000
            || !radius.is_finite()
            || !(0.01..=1000.).contains(&radius)
            || !speed.is_finite()
            || speed > 1000.
        {
            return Err("Invalid crowd agent".into());
        }
        let agent = NavAgent::new(obstacles, position, speed, max_snap)?;
        self.agents.insert(id, Member { agent, radius });
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.agents.remove(&id).is_some()
    }
    pub fn agent(&self, id: u64) -> Option<&NavAgent<'a>> {
        self.agents.get(&id).map(|m| &m.agent)
    }

    /// Stop one crowd member without removing its avoidance radius.
    pub fn stop(&mut self, id: u64) -> Result<(), String> {
        self.agents
            .get_mut(&id)
            .ok_or("Unknown crowd agent")?
            .agent
            .stop();
        Ok(())
    }

    pub fn set_speed(&mut self, id: u64, speed: f32) -> Result<(), String> {
        self.agents
            .get_mut(&id)
            .ok_or("Unknown crowd agent")?
            .agent
            .set_speed(speed)
    }

    /// Change one member's route preferences without affecting other members.
    pub fn set_filter(
        &mut self,
        id: u64,
        filter: NavQueryFilter,
        obstacles: &NavObstacles<'_>,
    ) -> Result<bool, String> {
        self.check(obstacles)?;
        self.agents
            .get_mut(&id)
            .ok_or("Unknown crowd agent")?
            .agent
            .set_filter(filter, obstacles)
    }

    pub fn set_target(
        &mut self,
        id: u64,
        target: Point,
        obstacles: &NavObstacles<'_>,
    ) -> Result<(), String> {
        self.check(obstacles)?;
        self.agents
            .get_mut(&id)
            .ok_or("Unknown crowd agent")?
            .agent
            .set_target(target, obstacles)?;
        Ok(())
    }

    /// Track a moving target without rebuilding the path for every small change.
    pub fn set_target_if_moved(
        &mut self,
        id: u64,
        target: Point,
        threshold: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<bool, String> {
        self.check(obstacles)?;
        self.agents
            .get_mut(&id)
            .ok_or("Unknown crowd agent")?
            .agent
            .set_target_if_moved(target, threshold, obstacles)
    }

    /// Substep at 0.1 seconds or less. Counts refer to agent substeps.
    pub fn advance(
        &mut self,
        seconds: f32,
        obstacles: &NavObstacles<'_>,
    ) -> Result<CrowdStep, String> {
        self.check(obstacles)?;
        if !seconds.is_finite() || !(0.0..=1.).contains(&seconds) {
            return Err("Invalid crowd time step".into());
        }
        let mut result = CrowdStep::default();
        if seconds == 0. {
            return Ok(result);
        }
        let steps = (seconds / 0.1).ceil() as usize;
        let dt = seconds / steps as f32;
        for _ in 0..steps {
            let mut samples = BTreeMap::new();
            let mut max_radius = 0f32;
            let mut max_speed = 0f32;
            for (&id, member) in &mut self.agents {
                let velocity = member.agent.preferred_velocity(dt, obstacles)?;
                let p = member.agent.position();
                max_radius = max_radius.max(member.radius);
                max_speed = max_speed.max(velocity[0].hypot(velocity[1]));
                samples.insert(
                    id,
                    Sample {
                        position: [p[0], p[2]],
                        height: p[1],
                        velocity,
                        radius: member.radius,
                    },
                );
            }
            let cell_size = (2. * (max_radius + max_speed * self.horizon)).max(0.1);
            let cell = |p: [f32; 2]| {
                (
                    (p[0] / cell_size).floor() as i64,
                    (p[1] / cell_size).floor() as i64,
                )
            };
            let mut grid = BTreeMap::<(i64, i64), Vec<u64>>::new();
            for (&id, sample) in &samples {
                grid.entry(cell(sample.position)).or_default().push(id);
            }
            let mut velocities = Vec::new();
            for (&id, &sample) in &samples {
                let (x, z) = cell(sample.position);
                let mut nearby = Vec::new();
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        if let Some(ids) = grid.get(&(x + dx, z + dz)) {
                            for &other in ids.iter().filter(|&&other| other != id) {
                                let neighbor = samples[&other];
                                let distance = (neighbor.position[0] - sample.position[0])
                                    .hypot(neighbor.position[1] - sample.position[1]);
                                let reach = sample.radius
                                    + neighbor.radius
                                    + (sample.velocity[0].hypot(sample.velocity[1])
                                        + neighbor.velocity[0].hypot(neighbor.velocity[1]))
                                        * self.horizon;
                                if distance <= reach
                                    && (sample.height - neighbor.height).abs()
                                        <= sample.radius + neighbor.radius
                                {
                                    nearby.push((distance, other, neighbor));
                                }
                            }
                        }
                    }
                }
                nearby.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let neighbors: Vec<_> = nearby.into_iter().take(32).map(|entry| entry.2).collect();
                velocities.push((id, choose_velocity(sample, &neighbors, self.horizon)));
            }
            for (id, velocity) in velocities {
                if velocity[0].hypot(velocity[1]) < 1e-5 {
                    continue;
                }
                if self
                    .agents
                    .get_mut(&id)
                    .unwrap()
                    .agent
                    .steer(velocity, dt)?
                {
                    result.moved += 1;
                } else {
                    result.constrained += 1;
                }
            }
        }
        Ok(result)
    }
}

fn choose_velocity(agent: Sample, neighbors: &[Sample], horizon: f32) -> [f32; 2] {
    let [vx, vz] = agent.velocity;
    let speed = vx.hypot(vz);
    if speed < 1e-5 {
        return [0.; 2];
    }
    let mut best = ([0.; 2], f32::INFINITY);
    for scale in [1., 0.5, 0.] {
        for (s, c) in [
            (0., 1.),
            (0.5, 0.8660254),
            (-0.5, 0.8660254),
            (0.8660254, 0.5),
            (-0.8660254, 0.5),
            (1., 0.),
            (-1., 0.),
        ] {
            let candidate = [(vx * c - vz * s) * scale, (vx * s + vz * c) * scale];
            let mut score =
                ((candidate[0] - vx).powi(2) + (candidate[1] - vz).powi(2)) / (speed * speed);
            for other in neighbors {
                if (agent.height - other.height).abs() > agent.radius + other.radius {
                    continue;
                }
                let p = [
                    other.position[0] - agent.position[0],
                    other.position[1] - agent.position[1],
                ];
                let v = [
                    candidate[0] - other.velocity[0],
                    candidate[1] - other.velocity[1],
                ];
                let vv = v[0] * v[0] + v[1] * v[1];
                let t = if vv > 1e-8 {
                    ((p[0] * v[0] + p[1] * v[1]) / vv).clamp(0., horizon)
                } else {
                    0.
                };
                let separation = (p[0] - v[0] * t).hypot(p[1] - v[1] * t);
                let radius = agent.radius + other.radius;
                if separation < radius {
                    score += 100. * (1. - t / horizon).powi(2)
                        + 20. * (1. - separation / radius).powi(2);
                }
            }
            if score < best.1 {
                best = (candidate, score);
            }
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crowd_tracks_targets_independently() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut crowd = NavCrowd::new(&obstacles, 1.).unwrap();
        crowd
            .insert(1, [1., 0., 1.], 1., 0.2, 0.1, &obstacles)
            .unwrap();
        crowd
            .insert(2, [1., 0., 2.], 1., 0.2, 0.1, &obstacles)
            .unwrap();
        assert!(crowd
            .set_target_if_moved(1, [3., 0., 1.], 0.2, &obstacles)
            .unwrap());
        assert!(!crowd
            .set_target_if_moved(1, [3.1, 0., 1.], 0.2, &obstacles)
            .unwrap());
        assert_eq!(crowd.agent(2).unwrap().target(), None);
        assert!(crowd
            .set_target_if_moved(99, [3., 0., 1.], 0.2, &obstacles)
            .is_err());
        let other = NavObstacles::new(&mesh);
        assert!(crowd
            .set_target_if_moved(1, [2., 0., 1.], 0.2, &other)
            .is_err());
    }
    use crate::{NavBuildSettings, NavMesh};
    use gana_core::HeightField;
    use std::collections::BTreeSet;

    #[test]
    fn shifted_crowd_preserves_member_routes() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let old = NavObstacles::new(&mesh);
        let mut crowd = NavCrowd::new(&old, 1.).unwrap();
        crowd.insert(1, [1., 0., 1.], 1., 0.2, 0.01, &old).unwrap();
        crowd.set_target(1, [3., 0., 1.], &old).unwrap();
        let delta = [64., 0., 32.];
        let shifted_mesh = mesh.shifted_origin(delta).unwrap();
        let shifted = old.rebind_shifted(&shifted_mesh, delta).unwrap();
        let mut copy = crowd.rebind_shifted(&old, &shifted, delta).unwrap();
        copy.advance(0.5, &shifted).unwrap();
        assert!((copy.agent(1).unwrap().position()[0] + 64. - 1.5).abs() < 1e-5);
        assert_eq!(crowd.agent(1).unwrap().position(), [1., 0., 1.]);
    }

    #[test]
    fn crowd_filters_are_independent() {
        let field = HeightField::flat(4, 4, 1., 0.).unwrap();
        let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
            .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut crowd = NavCrowd::new(&obstacles, 1.).unwrap();
        for id in [1, 2] {
            crowd
                .insert(id, [-1., 0., 0.], 1., 0.2, 0.01, &obstacles)
                .unwrap();
            crowd.set_target(id, [1., 0., 0.], &obstacles).unwrap();
        }
        let center = crowd.agent(1).unwrap().path().unwrap().polygons[1];
        let mut filter = NavQueryFilter::default();
        filter.set_excluded(center, true);
        assert!(crowd.set_filter(1, filter.clone(), &obstacles).unwrap());
        assert!(!crowd
            .agent(1)
            .unwrap()
            .path()
            .unwrap()
            .polygons
            .contains(&center));
        assert!(crowd
            .agent(2)
            .unwrap()
            .path()
            .unwrap()
            .polygons
            .contains(&center));
        assert!(crowd.set_filter(99, filter, &obstacles).is_err());
    }

    #[test]
    fn crowd_area_filters_replan_only_selected_members() {
        let field = HeightField::flat(4, 4, 1., 0.).unwrap();
        let mut mesh =
            NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
                .unwrap();
        mesh.set_polygon_area(4, 7).unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut crowd = NavCrowd::new(&obstacles, 1.).unwrap();
        for id in [1, 2] {
            crowd
                .insert(id, [-1., 0., 0.], 1., 0.2, 0.01, &obstacles)
                .unwrap();
            crowd.set_target(id, [1., 0., 0.], &obstacles).unwrap();
        }
        assert!(crowd
            .agent(1)
            .unwrap()
            .path()
            .unwrap()
            .polygons
            .contains(&4));
        let mut filter = NavQueryFilter::default();
        filter.set_area_excluded(7, true).unwrap();
        crowd.set_filter(1, filter, &obstacles).unwrap();
        assert!(!crowd
            .agent(1)
            .unwrap()
            .path()
            .unwrap()
            .polygons
            .contains(&4));
        assert!(crowd
            .agent(2)
            .unwrap()
            .path()
            .unwrap()
            .polygons
            .contains(&4));
    }

    #[test]
    fn crowd_steering_is_deterministic_and_avoids_head_on_motion() {
        let a = Sample {
            position: [-1., 0.],
            height: 0.,
            velocity: [1., 0.],
            radius: 0.3,
        };
        let b = Sample {
            position: [1., 0.],
            height: 0.,
            velocity: [-1., 0.],
            radius: 0.3,
        };
        let velocity = choose_velocity(a, &[b], 2.);
        assert_ne!(velocity, a.velocity);
        let upper = Sample { height: 5., ..b };
        assert_eq!(choose_velocity(a, &[upper], 2.), a.velocity);

        let field = HeightField::flat(13, 13, 1., 0.).unwrap();
        let mesh = NavMesh::from_heightfield(&field, NavBuildSettings::default(), &BTreeSet::new())
            .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let mut crowd = NavCrowd::new(&obstacles, 2.).unwrap();
        crowd
            .insert(1, [-2., 0., 0.25], 1., 0.3, 0.01, &obstacles)
            .unwrap();
        crowd
            .insert(2, [2., 0., 0.25], 1., 0.3, 0.01, &obstacles)
            .unwrap();
        crowd.set_target(1, [2., 0., 0.25], &obstacles).unwrap();
        crowd.set_target(2, [-2., 0., 0.25], &obstacles).unwrap();
        crowd.set_speed(1, 2.).unwrap();
        assert!(crowd.set_speed(1, -1.).is_err());
        crowd.stop(1).unwrap();
        assert_eq!(crowd.agent(1).unwrap().state(), crate::NavAgentState::Idle);
        assert!(crowd.stop(99).is_err());
        crowd.set_speed(1, 1.).unwrap();
        crowd.set_target(1, [2., 0., 0.25], &obstacles).unwrap();
        let mut moved = 0;
        for _ in 0..150 {
            moved += crowd.advance(0.1, &obstacles).unwrap().moved;
        }
        assert!(moved > 0);
        assert!(crowd.agent(1).unwrap().position()[0] > -2.);
        assert!(crowd.agent(2).unwrap().position()[0] < 2.);
        assert_eq!(
            crowd.agent(1).unwrap().state(),
            crate::NavAgentState::Arrived,
            "{:?} {:?}",
            crowd.agent(1).unwrap().position(),
            crowd.agent(2).unwrap().position()
        );
        assert_eq!(
            crowd.agent(2).unwrap().state(),
            crate::NavAgentState::Arrived
        );
    }
}
