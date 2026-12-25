use crate::{
    BehaviorStatus, NavAgent, NavAgentState, NavObstacles, NavQueryFilter, SceneBehaviorMailbox,
};
use std::collections::BTreeMap;

struct AgentBinding<'a> {
    agent: NavAgent<'a>,
    target: [f32; 3],
    generation: Option<u64>,
}

/// Services one named behavior action with registered navigation agents.
/// The caller owns scene transform updates and supplies the current obstacle set.
pub struct NavigationBehaviorHost<'a> {
    action: String,
    agents: BTreeMap<u64, AgentBinding<'a>>,
}

impl<'a> NavigationBehaviorHost<'a> {
    /// Rebind registered agents and targets to a shifted navigation frame.
    pub fn rebind_shifted<'b>(
        &self,
        old: &NavObstacles<'_>,
        new: &NavObstacles<'b>,
        delta: [f32; 3],
    ) -> Result<NavigationBehaviorHost<'b>, String> {
        old.check_shifted(new, delta)?;
        let mut agents = BTreeMap::new();
        for (&id, binding) in &self.agents {
            agents.insert(
                id,
                AgentBinding {
                    agent: binding.agent.rebind_shifted_checked(old, new, delta)?,
                    target: crate::spatial_origin::shifted_position(binding.target, delta)?,
                    generation: binding.generation,
                },
            );
        }
        Ok(NavigationBehaviorHost {
            action: self.action.clone(),
            agents,
        })
    }

    pub fn new(action: &str) -> Result<Self, String> {
        if action.trim().is_empty() || action.len() > 256 || action.chars().any(char::is_control) {
            return Err("Invalid navigation action name".into());
        }
        Ok(Self {
            action: action.into(),
            agents: BTreeMap::new(),
        })
    }

    pub fn register(
        &mut self,
        entity: u64,
        agent: NavAgent<'a>,
        target: [f32; 3],
    ) -> Result<(), String> {
        if entity == 0 || self.agents.contains_key(&entity) || !target.iter().all(|v| v.is_finite())
        {
            return Err("Invalid navigation behavior agent".into());
        }
        self.agents.insert(
            entity,
            AgentBinding {
                agent,
                target,
                generation: None,
            },
        );
        Ok(())
    }

    pub fn set_target(&mut self, entity: u64, target: [f32; 3]) -> Result<(), String> {
        if !target.iter().all(|v| v.is_finite()) {
            return Err("Invalid navigation behavior target".into());
        }
        self.agents
            .get_mut(&entity)
            .ok_or("Unknown navigation behavior agent")?
            .target = target;
        Ok(())
    }

    pub fn position(&self, entity: u64) -> Option<[f32; 3]> {
        self.agents
            .get(&entity)
            .map(|binding| binding.agent.position())
    }

    /// Update route preferences for one registered behavior agent.
    pub fn set_filter(
        &mut self,
        entity: u64,
        filter: NavQueryFilter,
        obstacles: &NavObstacles<'_>,
    ) -> Result<bool, String> {
        self.agents
            .get_mut(&entity)
            .ok_or("Unknown navigation behavior agent")?
            .agent
            .set_filter(filter, obstacles)
    }

    /// Apply agent positions to visual-only objects in a play session atomically.
    pub fn apply_positions(&self, session: &mut crate::PlaySession) -> Result<(), String> {
        let positions: Vec<_> = self
            .agents
            .iter()
            .map(|(&entity, binding)| (entity, binding.agent.position()))
            .collect();
        session.set_kinematic_positions(&positions)
    }

    pub fn remove(&mut self, entity: u64) -> bool {
        self.agents.remove(&entity).is_some()
    }

    /// Advance matching pending actions once. Cancellation stops the corresponding agent.
    pub fn update(
        &mut self,
        mailbox: &mut SceneBehaviorMailbox,
        obstacles: &NavObstacles<'_>,
        seconds: f32,
    ) -> Result<(), String> {
        if !seconds.is_finite() || seconds < 0. {
            return Err("Invalid navigation behavior step".into());
        }
        for binding in self.agents.values() {
            binding.agent.check_mesh(obstacles)?;
        }
        let pending: BTreeMap<_, _> = mailbox
            .pending_actions()
            .filter(|(_, name, _)| *name == self.action)
            .map(|(entity, _, generation)| (entity, generation))
            .collect();
        for (&entity, binding) in &mut self.agents {
            let generation = pending.get(&entity).copied();
            if generation != binding.generation {
                binding.agent.stop();
                binding.generation = generation;
            }
            let Some(generation) = generation else {
                continue;
            };
            binding
                .agent
                .set_target_if_moved(binding.target, 0., obstacles)?;
            let status = match binding.agent.advance(seconds, obstacles)? {
                NavAgentState::Arrived => Some(BehaviorStatus::Success),
                NavAgentState::Blocked | NavAgentState::Idle => Some(BehaviorStatus::Failure),
                NavAgentState::Moving => None,
            };
            if let Some(status) = status {
                mailbox.finish_action_instance(entity, &self.action, generation, status)?;
                binding.generation = None;
                binding.agent.stop();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityBehaviorContext, NavMesh, NavObstacle};

    #[test]
    fn shifted_host_preserves_pending_action_and_target() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let old = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&old, [1., 0., 1.], 1., 0.01).unwrap();
        let mut host = NavigationBehaviorHost::new("move").unwrap();
        host.register(1, agent, [3., 0., 1.]).unwrap();
        let mut mailbox = SceneBehaviorMailbox::new(16).unwrap();
        mailbox.action(1, "move", 0.);
        host.update(&mut mailbox, &old, 0.5).unwrap();
        let delta = [64., 0., 32.];
        let shifted_mesh = mesh.shifted_origin(delta).unwrap();
        let shifted = old.rebind_shifted(&shifted_mesh, delta).unwrap();
        let mut copy = host.rebind_shifted(&old, &shifted, delta).unwrap();
        copy.update(&mut mailbox, &shifted, 5.).unwrap();
        assert_eq!(mailbox.action(1, "move", 0.), BehaviorStatus::Success);
        assert_eq!(copy.position(1), Some([-61., 0., -31.]));
    }

    #[test]
    fn host_filters_report_blocked_behavior_actions() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 4.], [4., 0., 4.], [4., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let obstacles = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&obstacles, [1., 0., 1.], 1., 0.01).unwrap();
        let mut host = NavigationBehaviorHost::new("move").unwrap();
        host.register(1, agent, [3., 0., 1.]).unwrap();
        let mut filter = NavQueryFilter::default();
        filter.set_excluded(0, true);
        assert!(host.set_filter(1, filter.clone(), &obstacles).unwrap());
        assert!(host.set_filter(2, filter, &obstacles).is_err());
        let mut mailbox = SceneBehaviorMailbox::new(16).unwrap();
        mailbox.action(1, "move", 0.);
        host.update(&mut mailbox, &obstacles, 1.).unwrap();
        assert_eq!(mailbox.action(1, "move", 0.), BehaviorStatus::Failure);
    }

    #[test]
    fn navigation_host_moves_cancels_retargets_and_completes() {
        let mesh = NavMesh::new(
            vec![[0., 0., 0.], [0., 0., 8.], [8., 0., 8.], [8., 0., 0.]],
            vec![vec![0, 1, 2, 3]],
        )
        .unwrap();
        let mut obstacles = NavObstacles::new(&mesh);
        let agent = NavAgent::new(&obstacles, [1., 0., 1.], 2., 0.5).unwrap();
        let mut host = NavigationBehaviorHost::new("move").unwrap();
        host.register(7, agent, [5., 0., 1.]).unwrap();
        let mut mailbox = SceneBehaviorMailbox::new(16).unwrap();
        mailbox.action(7, "move", 0.);
        host.update(&mut mailbox, &obstacles, 0.5).unwrap();
        assert!(host.position(7).unwrap()[0] > 1.);
        let mut scene = gana_core::Scene::default();
        scene.objects.push(gana_core::SceneObject {
            id: 7,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
            transform: Default::default(),
        });
        let mut play = crate::PlaySession::new(&scene, [0.; 3]).unwrap();
        host.apply_positions(&mut play).unwrap();
        assert_eq!(
            play.scene().objects[0].transform.position,
            host.position(7).unwrap()
        );
        assert_eq!(scene.objects[0].transform.position, [0.; 3]);
        mailbox.abort(7, "move");
        host.update(&mut mailbox, &obstacles, 0.5).unwrap();
        let stopped = host.position(7).unwrap();
        host.update(&mut mailbox, &obstacles, 0.5).unwrap();
        assert_eq!(host.position(7).unwrap(), stopped);
        host.set_target(7, [3., 0., 1.]).unwrap();
        mailbox.action(7, "move", 0.);
        host.update(&mut mailbox, &obstacles, 2.).unwrap();
        assert_eq!(mailbox.action(7, "move", 0.), BehaviorStatus::Success);
        obstacles
            .set_box(1, NavObstacle::new([0., -1., 0.], [8., 1., 8.]).unwrap())
            .unwrap();
        mailbox.action(7, "move", 0.);
        host.update(&mut mailbox, &obstacles, 1.).unwrap();
        assert_eq!(mailbox.action(7, "move", 0.), BehaviorStatus::Failure);
    }
}
