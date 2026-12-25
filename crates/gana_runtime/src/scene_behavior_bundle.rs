use crate::{SceneBehaviorDocument, SceneBehaviorGraphDocument, TimedBehaviorActions};
use gana_core::Scene;
use std::{fmt::Write, io::Read, path::Path};

const HEADER_V1: &str = "gana-scene-behavior-bundle 1";
const HEADER_V2: &str = "gana-scene-behavior-bundle 2";
const MAX_BYTES: usize = 50 * 1024 * 1024;

/// Advisory findings. External hosts may initialize slots or consume conditions
/// outside the scene's visual graph.
#[derive(Debug, PartialEq, Eq)]
pub enum GraphBindingFinding {
    UnusedCondition {
        entity: u64,
        condition: String,
    },
    SlotNotWritten {
        entity: u64,
        condition: String,
        slot: u16,
    },
}

/// Authored behaviors and their visual-script bindings, stored together.
#[derive(Clone, Default)]
pub struct SceneBehaviorBundle {
    pub behaviors: SceneBehaviorDocument,
    pub graph: SceneBehaviorGraphDocument,
    pub timed_actions: TimedBehaviorActions,
}

impl SceneBehaviorBundle {
    /// Audit authored bindings without executing the graph. Conditions supplied
    /// by an external host are permitted and are not treated as errors.
    pub fn graph_binding_findings(
        &self,
        scene: &Scene,
    ) -> Result<Vec<GraphBindingFinding>, String> {
        self.validate(scene)?;
        if self.graph.bindings().is_empty() {
            return Ok(Vec::new());
        }
        let graph = crate::Graph::decode(
            scene
                .visual_graph
                .as_deref()
                .ok_or("Missing visual graph")?,
        )?;
        let analysis = graph.analyze()?;
        let mut findings = Vec::new();
        for (&entity, bindings) in self.graph.bindings() {
            let machine = &self.behaviors.bindings()[&entity];
            let mut used = std::collections::BTreeSet::new();
            for state in machine.states() {
                for node in state.behavior.nodes() {
                    if let crate::BehaviorNode::Condition(name) = node {
                        used.insert(name.as_str());
                    }
                }
            }
            for transition in machine.transitions() {
                used.insert(transition.condition.as_str());
            }
            for (condition, slot) in bindings.slots() {
                if !used.contains(condition) {
                    findings.push(GraphBindingFinding::UnusedCondition {
                        entity,
                        condition: condition.into(),
                    });
                }
                if analysis.written_slots.binary_search(&slot).is_err() {
                    findings.push(GraphBindingFinding::SlotNotWritten {
                        entity,
                        condition: condition.into(),
                        slot,
                    });
                }
            }
        }
        Ok(findings)
    }

    /// Copy a behavior and any associated graph bindings as one edit.
    pub fn copy_binding(&mut self, source: u64, destination: u64) -> Result<(), String> {
        self.graph.validate(&self.behaviors)?;
        let mut next = self.clone();
        next.behaviors.copy_binding(source, destination)?;
        if let Some(bindings) = self.graph.bindings().get(&source) {
            next.graph.set(destination, bindings.clone())?;
        }
        next.graph.validate(&next.behaviors)?;
        *self = next;
        Ok(())
    }

    /// Remap behavior and graph IDs atomically.
    pub fn remap_objects(
        &mut self,
        mapping: &std::collections::BTreeMap<u64, u64>,
    ) -> Result<(), String> {
        self.graph.validate(&self.behaviors)?;
        let mut next = self.clone();
        next.behaviors.remap_objects(mapping)?;
        next.graph.remap_objects(mapping)?;
        next.graph.validate(&next.behaviors)?;
        *self = next;
        Ok(())
    }

    pub fn remove_binding(&mut self, entity: u64) -> bool {
        let removed = self.behaviors.remove(entity);
        self.graph.remove(entity);
        removed
    }

    pub fn validate(&self, scene: &Scene) -> Result<(), String> {
        self.behaviors.validate_scene(scene)?;
        self.graph.validate(&self.behaviors)?;
        if let Some(graph) = scene.visual_graph.as_deref() {
            let graph = crate::Graph::decode(graph)?;
            graph.compile()?;
            graph.validate_scene_references(scene)?;
        } else if !self.graph.bindings().is_empty() {
            return Err("Scene behavior bindings require a visual graph".into());
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<String, String> {
        self.graph.validate(&self.behaviors)?;
        let behaviors = self.behaviors.encode()?;
        let graph = self.graph.encode()?;
        let has_timed_actions = !self.timed_actions.durations().is_empty();
        let header = if has_timed_actions {
            HEADER_V2
        } else {
            HEADER_V1
        };
        let mut out = format!("{header}\n");
        writeln!(&mut out, "behaviors {}", behaviors.len()).map_err(|e| e.to_string())?;
        out.push_str(&behaviors);
        writeln!(&mut out, "graph {}", graph.len()).map_err(|e| e.to_string())?;
        out.push_str(&graph);
        if has_timed_actions {
            let actions = self.timed_actions.encode();
            writeln!(&mut out, "timed-actions {}", actions.len()).map_err(|e| e.to_string())?;
            out.push_str(&actions);
        }
        if out.len() > MAX_BYTES {
            return Err("Scene behavior bundle is too large".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Scene behavior bundle is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let (header, mut rest) = normalized
            .split_once('\n')
            .ok_or("Invalid behavior bundle")?;
        if header != HEADER_V1 && header != HEADER_V2 {
            return Err("Unsupported behavior bundle".into());
        }
        fn section<'a>(rest: &mut &'a str, label: &str) -> Result<&'a str, String> {
            let (line, tail) = rest.split_once('\n').ok_or("Incomplete behavior bundle")?;
            let length: usize = line
                .strip_prefix(label)
                .and_then(|v| v.strip_prefix(' '))
                .ok_or("Invalid behavior bundle section")?
                .parse()
                .map_err(|_| "Invalid behavior bundle length")?;
            if !tail.is_char_boundary(length) {
                return Err("Invalid behavior bundle length".into());
            }
            let (data, tail) = tail.split_at(length);
            *rest = tail;
            Ok(data)
        }
        let behaviors = SceneBehaviorDocument::decode(section(&mut rest, "behaviors")?)?;
        let graph = SceneBehaviorGraphDocument::decode(section(&mut rest, "graph")?)?;
        let timed_actions = if header == HEADER_V2 {
            TimedBehaviorActions::decode(section(&mut rest, "timed-actions")?)?
        } else {
            TimedBehaviorActions::default()
        };
        if !rest.is_empty() {
            return Err("Unexpected behavior bundle data".into());
        }
        graph.validate(&behaviors)?;
        Ok(Self {
            behaviors,
            graph,
            timed_actions,
        })
    }

    pub fn save(&self, path: &Path, scene: &Scene) -> Result<(), String> {
        self.validate(scene)?;
        gana_core::scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path, scene: &Scene) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let bundle = Self::decode(&text)?;
        bundle.validate(scene)?;
        Ok(bundle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, GraphBehaviorBindings,
        GraphComparison, MachineDocumentState, PlaySession, SimulationLodConfig,
    };
    use gana_core::{SceneObject, Transform};

    #[test]
    fn binding_audit_distinguishes_unused_conditions_and_external_slots() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
            transform: Transform::default(),
        });
        let graph = crate::Graph {
            nodes: vec![
                crate::GraphNode {
                    id: 1,
                    kind: crate::NodeKind::Tick,
                },
                crate::GraphNode {
                    id: 2,
                    kind: crate::NodeKind::Number(1.0),
                },
                crate::GraphNode {
                    id: 3,
                    kind: crate::NodeKind::SetNumber(2),
                },
            ],
            exec: vec![crate::ExecLink {
                from: 1,
                port: crate::ExecPort::Next,
                to: 3,
            }],
            data: vec![crate::DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        };
        scene.visual_graph = Some(graph.encode().unwrap());
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Condition("ready".into())])
                    .unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut bundle = SceneBehaviorBundle::default();
        bundle.behaviors.set(1, machine).unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 2, GraphComparison::Greater, 0.0)
            .unwrap();
        bindings
            .bind_condition("typo", 3, GraphComparison::Equal, 1.0)
            .unwrap();
        bundle.graph.set(1, bindings).unwrap();
        assert_eq!(
            bundle.graph_binding_findings(&scene).unwrap(),
            vec![
                GraphBindingFinding::UnusedCondition {
                    entity: 1,
                    condition: "typo".into()
                },
                GraphBindingFinding::SlotNotWritten {
                    entity: 1,
                    condition: "typo".into(),
                    slot: 3
                },
            ]
        );
    }

    #[test]
    fn bundle_rejects_missing_graph_object_before_runtime_attachment() {
        let graph = crate::Graph {
            nodes: vec![crate::GraphNode {
                id: 12,
                kind: crate::NodeKind::InteractObject(42),
            }],
            ..Default::default()
        };
        let mut scene = Scene {
            visual_graph: Some(graph.encode().unwrap()),
            ..Default::default()
        };
        let bundle = SceneBehaviorBundle::default();
        assert!(bundle.validate(&scene).unwrap_err().contains("42"));
        scene.objects.push(SceneObject {
            id: 42,
            parent: None,
            mesh: None,
            material: None,
            name: "Target".into(),
            transform: Transform::default(),
        });
        bundle.validate(&scene).unwrap();
        PlaySession::new(&scene, [0.; 3])
            .unwrap()
            .attach_graph(&graph)
            .unwrap();
    }

    #[test]
    fn behavior_bundle_validates_and_attaches_as_a_unit() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 1,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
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
        let mut bundle = SceneBehaviorBundle::default();
        bundle.behaviors.set(1, machine).unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 0, GraphComparison::Equal, 1.)
            .unwrap();
        bundle.graph.set(1, bindings).unwrap();
        assert!(bundle.validate(&scene).is_err());
        scene.visual_graph = Some(crate::Graph::default().encode().unwrap());
        let encoded = bundle.encode().unwrap();
        let decoded = SceneBehaviorBundle::decode(&encoded).unwrap();
        assert_eq!(decoded.encode().unwrap(), encoded);
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.attach_scene_behavior_bundle(&decoded, SimulationLodConfig::default(), 16)
            .unwrap();
        assert!(play.advance(1. / 60.).is_ok());
        assert!(SceneBehaviorBundle::decode(&encoded[..encoded.len() - 1]).is_err());
        let mut invalid = decoded.clone();
        invalid
            .graph
            .set(2, GraphBehaviorBindings::default())
            .unwrap();
        assert!(invalid.encode().is_err());
    }
}

#[cfg(test)]
mod timed_bundle_tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, MachineDocumentState, PlaySession,
        SimulationLodConfig,
    };
    use gana_core::{SceneObject, Transform};

    #[test]
    fn timed_actions_survive_bundle_and_complete_in_play() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 4,
            parent: None,
            mesh: None,
            material: None,
            name: "Actor".into(),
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
        let mut bundle = SceneBehaviorBundle::default();
        bundle.behaviors.set(4, machine).unwrap();
        bundle.timed_actions.set_duration("wait", 0.).unwrap();
        let encoded = bundle.encode().unwrap();
        assert!(encoded.starts_with(HEADER_V2));
        let loaded = SceneBehaviorBundle::decode(&encoded).unwrap();
        assert_eq!(loaded.encode().unwrap(), encoded);
        let mut play = PlaySession::new(&scene, [0.; 3]).unwrap();
        play.attach_scene_behavior_bundle(&loaded, SimulationLodConfig::default(), 16)
            .unwrap();
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.scene_behaviors()
                .unwrap()
                .mailbox()
                .pending_actions()
                .count(),
            0
        );
        play.advance(1. / 60.).unwrap();
        assert_eq!(
            play.scene_behaviors()
                .unwrap()
                .mailbox()
                .active_actions()
                .count(),
            0
        );
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, GraphBehaviorBindings,
        GraphComparison, MachineDocumentState,
    };
    use std::collections::BTreeMap;

    #[test]
    fn bundle_edits_keep_graph_and_behavior_ids_in_sync() {
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut bundle = SceneBehaviorBundle::default();
        bundle.behaviors.set(1, machine).unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 0, GraphComparison::Equal, 1.)
            .unwrap();
        bundle.graph.set(1, bindings).unwrap();
        bundle.copy_binding(1, 2).unwrap();
        assert!(bundle.graph.bindings().contains_key(&2));
        let before = bundle.encode().unwrap();
        assert!(bundle.remap_objects(&BTreeMap::from([(1, 2)])).is_err());
        assert_eq!(bundle.encode().unwrap(), before);
        bundle
            .remap_objects(&BTreeMap::from([(1, 3), (2, 4)]))
            .unwrap();
        assert!(bundle.behaviors.bindings().contains_key(&3));
        assert!(bundle.graph.bindings().contains_key(&4));
        assert!(bundle.remove_binding(3));
        assert!(!bundle.graph.bindings().contains_key(&3));
    }
}
