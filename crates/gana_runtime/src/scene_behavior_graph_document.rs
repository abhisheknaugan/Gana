use crate::{GraphBehaviorBindings, SceneBehaviorDocument};
use std::{collections::BTreeMap, fmt::Write, io::Read, path::Path};

const HEADER: &str = "gana-scene-behavior-graph 1";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ENTITIES: usize = 4096;

/// Portable visual-script condition bindings for scene behavior entities.
#[derive(Clone, Default)]
pub struct SceneBehaviorGraphDocument {
    bindings: BTreeMap<u64, GraphBehaviorBindings>,
}

impl SceneBehaviorGraphDocument {
    pub fn bindings(&self) -> &BTreeMap<u64, GraphBehaviorBindings> {
        &self.bindings
    }

    pub fn set(&mut self, entity: u64, bindings: GraphBehaviorBindings) -> Result<(), String> {
        if entity == 0
            || (self.bindings.len() >= MAX_ENTITIES && !self.bindings.contains_key(&entity))
        {
            return Err("Invalid scene graph binding entity".into());
        }
        self.bindings.insert(entity, bindings);
        Ok(())
    }

    pub fn remove(&mut self, entity: u64) -> bool {
        self.bindings.remove(&entity).is_some()
    }

    /// Remap entity IDs together, rejecting collisions without changing the document.
    pub fn remap_objects(&mut self, mapping: &BTreeMap<u64, u64>) -> Result<(), String> {
        let mut next = BTreeMap::new();
        for (&id, bindings) in &self.bindings {
            let destination = mapping.get(&id).copied().unwrap_or(id);
            if destination == 0 || next.insert(destination, bindings.clone()).is_some() {
                return Err("Invalid or duplicate graph binding entity".into());
            }
        }
        self.bindings = next;
        Ok(())
    }

    pub fn validate(&self, behaviors: &SceneBehaviorDocument) -> Result<(), String> {
        if self
            .bindings
            .keys()
            .any(|id| !behaviors.bindings().contains_key(id))
        {
            return Err("Graph binding references an unknown scene behavior".into());
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!("{HEADER}\n");
        for (entity, bindings) in &self.bindings {
            let data = bindings.encode();
            writeln!(&mut out, "entity {entity} {}", data.len()).map_err(|e| e.to_string())?;
            out.push_str(&data);
            if out.len() > MAX_BYTES {
                return Err("Scene graph bindings are too large".into());
            }
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Scene graph bindings are too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let (header, mut rest) = normalized
            .split_once('\n')
            .ok_or("Invalid scene graph bindings")?;
        if header != HEADER {
            return Err("Unsupported scene graph bindings".into());
        }
        let mut result = Self::default();
        while !rest.is_empty() {
            let (line, tail) = rest
                .split_once('\n')
                .ok_or("Incomplete scene graph bindings")?;
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["entity", entity, size] = fields.as_slice() else {
                return Err("Invalid scene graph binding header".into());
            };
            let entity: u64 = entity.parse().map_err(|_| "Invalid scene graph entity")?;
            let size: usize = size.parse().map_err(|_| "Invalid scene graph length")?;
            if !tail.is_char_boundary(size) || result.bindings.contains_key(&entity) {
                return Err("Invalid or duplicate scene graph binding".into());
            }
            let (data, next) = tail.split_at(size);
            result.set(entity, GraphBehaviorBindings::decode(data)?)?;
            rest = next;
        }
        Ok(result)
    }

    pub fn save(&self, path: &Path, behaviors: &SceneBehaviorDocument) -> Result<(), String> {
        self.validate(behaviors)?;
        gana_core::scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path, behaviors: &SceneBehaviorDocument) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let result = Self::decode(&text)?;
        result.validate(behaviors)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, GraphComparison,
        MachineDocumentState, SceneBehaviorRuntime, SimulationLodConfig,
    };
    use gana_core::{Scene, SceneObject, Transform};

    #[test]
    fn scene_graph_document_roundtrips_and_applies_atomically() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 7,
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
        let mut behaviors = SceneBehaviorDocument::default();
        behaviors.set(7, machine).unwrap();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 0, GraphComparison::Greater, 0.5)
            .unwrap();
        let mut document = SceneBehaviorGraphDocument::default();
        document.set(7, bindings.clone()).unwrap();
        let encoded = document.encode().unwrap();
        let decoded = SceneBehaviorGraphDocument::decode(&encoded).unwrap();
        assert_eq!(decoded.encode().unwrap(), encoded);
        decoded.validate(&behaviors).unwrap();
        let mut runtime = SceneBehaviorRuntime::new(
            &behaviors,
            &scene,
            SimulationLodConfig::default(),
            1. / 60.,
            16,
        )
        .unwrap();
        runtime.apply_graph_document(&decoded).unwrap();
        assert!(runtime.tick(&scene, [0., 0.], None).is_err());
        let mut invalid = decoded.clone();
        invalid.set(9, bindings).unwrap();
        assert!(invalid.validate(&behaviors).is_err());
        assert!(runtime.apply_graph_document(&invalid).is_err());
        assert!(runtime.tick(&scene, [0., 0.], None).is_err());
        assert!(SceneBehaviorGraphDocument::decode(&encoded[..encoded.len() - 1]).is_err());
        assert!(SceneBehaviorGraphDocument::decode(
            "gana-scene-behavior-graph 1\nentity 7 9999999999999999999999999\n"
        )
        .is_err());
    }
}
