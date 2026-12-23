use crate::{
    BehaviorMachineCheckpoint, BehaviorMachineStep, GraphBehaviorBindings, GraphState,
    SceneBehaviorDocument, SceneBehaviorMachines, SceneBehaviorMailbox, SimulationLodConfig,
    SimulationTier,
};
use gana_core::Scene;
use std::collections::BTreeMap;

/// Owns scene AI scheduling, graph conditions and the host action mailbox.
#[derive(Clone)]
pub struct SceneBehaviorRuntime {
    machines: SceneBehaviorMachines,
    mailbox: SceneBehaviorMailbox,
    graph_bindings: BTreeMap<u64, GraphBehaviorBindings>,
    timed_actions: Option<crate::TimedBehaviorActions>,
    fixed_seconds: f64,
}

impl SceneBehaviorRuntime {
    pub fn new(
        document: &SceneBehaviorDocument,
        scene: &Scene,
        config: SimulationLodConfig,
        fixed_seconds: f64,
        mailbox_capacity: usize,
    ) -> Result<Self, String> {
        Ok(Self {
            machines: document.instantiate(scene, config, fixed_seconds)?,
            mailbox: SceneBehaviorMailbox::new(mailbox_capacity)?,
            graph_bindings: BTreeMap::new(),
            timed_actions: None,
            fixed_seconds,
        })
    }

    pub fn mailbox(&self) -> &SceneBehaviorMailbox {
        &self.mailbox
    }
    pub fn mailbox_mut(&mut self) -> &mut SceneBehaviorMailbox {
        &mut self.mailbox
    }

    /// Service a standalone player with no external gameplay action host.
    /// Unconfigured actions fail explicitly; lifecycle events are drained.
    pub fn service_standalone_actions(&mut self) -> (Vec<(u64, String)>, u64) {
        let unhandled: Vec<_> = self
            .mailbox
            .pending_actions()
            .filter(|(_, name, _)| {
                self.timed_actions
                    .as_ref()
                    .is_none_or(|actions| !actions.durations().contains_key(*name))
            })
            .map(|(entity, name, generation)| (entity, name.to_owned(), generation))
            .collect();
        let mut failed = Vec::new();
        for (entity, name, generation) in unhandled {
            if self
                .mailbox
                .finish_action_instance(entity, &name, generation, crate::BehaviorStatus::Failure)
                .is_ok()
            {
                failed.push((entity, name));
            }
        }
        self.mailbox.drain_events().for_each(drop);
        let dropped = self.mailbox.take_dropped_events();
        (failed, dropped)
    }

    /// Install an optional host for explicitly configured timed actions.
    pub fn set_timed_actions(&mut self, mut actions: Option<crate::TimedBehaviorActions>) {
        if let Some(actions) = &mut actions {
            actions.clear_running();
        }
        self.timed_actions = actions;
    }

    pub fn bind_graph(
        &mut self,
        entity: u64,
        bindings: GraphBehaviorBindings,
    ) -> Result<(), String> {
        if self.machines.tier(entity).is_none() {
            return Err("Unknown behavior entity".into());
        }
        self.graph_bindings.insert(entity, bindings);
        Ok(())
    }

    /// Replace all graph bindings after validating every entity.
    pub fn apply_graph_document(
        &mut self,
        document: &crate::SceneBehaviorGraphDocument,
    ) -> Result<(), String> {
        if document
            .bindings()
            .keys()
            .any(|id| self.machines.tier(*id).is_none())
        {
            return Err("Graph binding references an unknown behavior entity".into());
        }
        self.graph_bindings = document.bindings().clone();
        Ok(())
    }

    pub fn unbind_graph(&mut self, entity: u64) -> bool {
        self.graph_bindings.remove(&entity).is_some()
    }

    pub fn tier(&self, entity: u64) -> Option<SimulationTier> {
        self.machines.tier(entity)
    }

    /// Save machine and scheduling state. Host effects and timers are not included.
    pub fn encode_checkpoint(&self) -> Result<String, String> {
        self.machines.encode_checkpoint()
    }

    /// Restore machine and scheduling state; host actions must be recreated.
    pub fn restore_checkpoint(&mut self, text: &str) -> Result<(), String> {
        self.machines.restore_checkpoint(text, &mut self.mailbox)?;
        if let Some(actions) = &mut self.timed_actions {
            actions.clear_running();
        }
        Ok(())
    }

    pub fn checkpoint(&self, entity: u64) -> Result<Option<BehaviorMachineCheckpoint>, String> {
        self.machines.checkpoint(entity)
    }

    pub fn restore(
        &mut self,
        entity: u64,
        checkpoint: &BehaviorMachineCheckpoint,
    ) -> Result<bool, String> {
        self.machines.restore(entity, checkpoint, &mut self.mailbox)
    }

    pub fn remove(&mut self, entity: u64) -> bool {
        if !self.machines.remove(entity, &mut self.mailbox) {
            return false;
        }
        self.graph_bindings.remove(&entity);
        self.mailbox.remove_entity(entity);
        true
    }

    /// Cancel all running actions and retain their events in the mailbox.
    pub fn shutdown(&mut self) {
        let entities: Vec<_> = self.machines.entities().collect();
        for entity in entities {
            self.remove(entity);
        }
    }

    /// Advance one fixed tick using the current graph state. Invalid inputs leave
    /// the mailbox unchanged.
    pub fn tick(
        &mut self,
        scene: &Scene,
        observer: [f64; 2],
        graph: Option<&GraphState>,
    ) -> Result<Vec<(u64, BehaviorMachineStep)>, String> {
        if !self.graph_bindings.is_empty() {
            let graph = graph.ok_or("Scene behaviors require a visual graph state")?;
            let mut mailbox = self.mailbox.clone();
            for (&entity, bindings) in &self.graph_bindings {
                mailbox.sync_graph(entity, bindings, graph)?;
            }
            let steps = self.machines.tick(scene, observer, &mut mailbox)?;
            if let Some(actions) = &mut self.timed_actions {
                actions.advance(&mut mailbox, self.fixed_seconds)?;
            }
            self.mailbox = mailbox;
            return Ok(steps);
        }
        let steps = self.machines.tick(scene, observer, &mut self.mailbox)?;
        if let Some(actions) = &mut self.timed_actions {
            actions.advance(&mut self.mailbox, self.fixed_seconds)?;
        }
        Ok(steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, GraphComparison,
        MachineDocumentState,
    };
    use gana_core::{SceneObject, Transform};

    #[test]
    fn graph_bound_runtime_rejects_missing_graph_without_advancing() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 3,
            parent: None,
            mesh: None,
            material: None,
            name: "actor".into(),
            transform: Transform::default(),
        });
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut doc = SceneBehaviorDocument::default();
        doc.set(3, machine).unwrap();
        let mut runtime =
            SceneBehaviorRuntime::new(&doc, &scene, SimulationLodConfig::default(), 1. / 60., 8)
                .unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 0, GraphComparison::Greater, 0.)
            .unwrap();
        assert!(runtime.bind_graph(4, bindings.clone()).is_err());
        runtime.bind_graph(3, bindings).unwrap();
        assert!(runtime.tick(&scene, [0., 0.], None).is_err());
        assert_eq!(runtime.mailbox().active_actions().count(), 0);
        runtime
            .tick(&scene, [0., 0.], Some(&GraphState::default()))
            .unwrap();
        assert_eq!(runtime.mailbox().active_actions().count(), 1);
        assert!(runtime.remove(3));
        assert_eq!(runtime.mailbox().active_actions().count(), 0);
    }
}

#[cfg(test)]
mod standalone_tests {
    use super::*;
    use crate::{BehaviorDocument, BehaviorMachineDocument, BehaviorNode, MachineDocumentState};
    use gana_core::{SceneObject, Transform};

    #[test]
    fn standalone_player_fails_unhandled_actions_and_drains_events() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 2,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
            transform: Transform::default(),
        });
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Action("walk".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut document = SceneBehaviorDocument::default();
        document.set(2, machine).unwrap();
        let mut runtime = SceneBehaviorRuntime::new(
            &document,
            &scene,
            SimulationLodConfig::default(),
            1. / 60.,
            8,
        )
        .unwrap();
        runtime.tick(&scene, [0., 0.], None).unwrap();
        let (failed, dropped) = runtime.service_standalone_actions();
        assert_eq!(failed, [(2, "walk".into())]);
        assert_eq!(dropped, 0);
        assert_eq!(runtime.mailbox_mut().drain_events().count(), 0);
        let steps = runtime.tick(&scene, [0., 0.], None).unwrap();
        assert_eq!(steps[0].1.status, crate::BehaviorStatus::Failure);
    }
}
