use crate::{SceneBehaviorDocument, SceneBehaviorGraphDocument};
use gana_core::Scene;
use std::{fmt::Write, io::Read, path::Path};

const HEADER: &str = "gana-scene-behavior-bundle 1";
const MAX_BYTES: usize = 50 * 1024 * 1024;

/// Authored behaviors and their visual-script bindings, stored together.
#[derive(Clone, Default)]
pub struct SceneBehaviorBundle {
    pub behaviors: SceneBehaviorDocument,
    pub graph: SceneBehaviorGraphDocument,
}

impl SceneBehaviorBundle {
    pub fn validate(&self, scene: &Scene) -> Result<(), String> {
        self.behaviors.validate_scene(scene)?;
        self.graph.validate(&self.behaviors)?;
        if !self.graph.bindings().is_empty() {
            let graph = scene
                .visual_graph
                .as_deref()
                .ok_or("Scene behavior bindings require a visual graph")?;
            crate::Graph::decode(graph)?.compile()?;
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<String, String> {
        self.graph.validate(&self.behaviors)?;
        let behaviors = self.behaviors.encode()?;
        let graph = self.graph.encode()?;
        let mut out = format!("{HEADER}\n");
        writeln!(&mut out, "behaviors {}", behaviors.len()).map_err(|e| e.to_string())?;
        out.push_str(&behaviors);
        writeln!(&mut out, "graph {}", graph.len()).map_err(|e| e.to_string())?;
        out.push_str(&graph);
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
        if header != HEADER {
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
        if !rest.is_empty() {
            return Err("Unexpected behavior bundle data".into());
        }
        graph.validate(&behaviors)?;
        Ok(Self { behaviors, graph })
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
