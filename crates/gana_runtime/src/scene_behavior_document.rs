use crate::{BehaviorMachineDocument, SceneBehaviorMachines, SimulationLodConfig};
use gana_core::Scene;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
use std::{io::Read, path::Path};

const HEADER: &str = "gana-scene-behavior 1";
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_BINDINGS: usize = 4096;

/// Portable authored machine bindings keyed by stable scene object ID.
#[derive(Clone, Default)]
pub struct SceneBehaviorDocument {
    bindings: BTreeMap<u64, BehaviorMachineDocument>,
}

impl SceneBehaviorDocument {
    pub fn bindings(&self) -> &BTreeMap<u64, BehaviorMachineDocument> {
        &self.bindings
    }

    pub fn set(&mut self, id: u64, machine: BehaviorMachineDocument) -> Result<(), String> {
        if id == 0 || (!self.bindings.contains_key(&id) && self.bindings.len() >= MAX_BINDINGS) {
            return Err("Invalid scene behavior binding".into());
        }
        machine.encode()?;
        self.bindings.insert(id, machine);
        Ok(())
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.bindings.remove(&id).is_some()
    }

    /// Copy an authored binding when a scene object is duplicated.
    pub fn copy_binding(&mut self, source: u64, destination: u64) -> Result<(), String> {
        if destination == 0 || self.bindings.contains_key(&destination) {
            return Err("Invalid destination behavior binding".into());
        }
        let machine = self
            .bindings
            .get(&source)
            .ok_or("Missing source behavior binding")?
            .clone();
        self.set(destination, machine)
    }

    /// Apply object ID changes together, rejecting collisions with unchanged bindings.
    pub fn remap_objects(&mut self, mapping: &BTreeMap<u64, u64>) -> Result<(), String> {
        let mut next = BTreeMap::new();
        for (&id, machine) in &self.bindings {
            let destination = mapping.get(&id).copied().unwrap_or(id);
            if destination == 0 || next.insert(destination, machine.clone()).is_some() {
                return Err("Invalid or duplicate behavior object ID".into());
            }
        }
        self.bindings = next;
        Ok(())
    }

    pub fn validate_scene(&self, scene: &Scene) -> Result<(), String> {
        scene.world_transforms()?;
        let ids: BTreeSet<_> = scene.objects.iter().map(|o| o.id).collect();
        if self.bindings.keys().any(|id| !ids.contains(id)) {
            return Err("Behavior binding references a missing scene object".into());
        }
        Ok(())
    }

    pub fn save(&self, path: &Path, scene: &Scene) -> Result<(), String> {
        self.validate_scene(scene)?;
        gana_core::scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path, scene: &Scene) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let document = Self::decode(&text)?;
        document.validate_scene(scene)?;
        Ok(document)
    }

    pub fn instantiate(
        &self,
        scene: &Scene,
        config: SimulationLodConfig,
        fixed_seconds: f64,
    ) -> Result<SceneBehaviorMachines, String> {
        self.validate_scene(scene)?;
        let mut machines = SceneBehaviorMachines::new(config, fixed_seconds)?;
        let positions = crate::scene_behavior::positions(scene)?;
        for (&id, document) in &self.bindings {
            machines.register_position(id, positions[&id], document.build()?)?;
        }
        Ok(machines)
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!("{HEADER}\n");
        for (&id, document) in &self.bindings {
            let machine = document.encode()?;
            writeln!(&mut out, "object {id} {}", machine.len()).map_err(|e| e.to_string())?;
            out.push_str(&machine);
            if out.len() > MAX_BYTES {
                return Err("Scene behavior file is too large".into());
            }
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Scene behavior file is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let (header, mut text) = normalized
            .split_once('\n')
            .ok_or("Invalid scene behavior document")?;
        if header != HEADER {
            return Err("Unsupported scene behavior document".into());
        }
        let mut result = Self::default();
        while !text.is_empty() {
            let (line, rest) = text
                .split_once('\n')
                .ok_or("Invalid scene behavior record")?;
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["object", id, len] = fields.as_slice() else {
                return Err("Invalid scene behavior record".into());
            };
            let id: u64 = id.parse().map_err(|_| "Invalid behavior object ID")?;
            let len: usize = len.parse().map_err(|_| "Invalid behavior length")?;
            if !rest.is_char_boundary(len) || result.bindings.contains_key(&id) {
                return Err("Invalid or duplicate behavior binding".into());
            }
            let (machine, rest) = rest.split_at(len);
            result.set(id, BehaviorMachineDocument::decode(machine)?)?;
            text = rest;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BehaviorDocument, BehaviorNode, MachineDocumentState};
    use gana_core::{SceneObject, Transform};

    #[test]
    fn scene_behavior_documents_validate_bindings_and_instantiate() {
        let mut scene = Scene::default();
        scene.objects.push(SceneObject {
            id: 42,
            parent: None,
            name: "actor".into(),
            mesh: None,
            material: None,
            transform: Transform::default(),
        });
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut doc = SceneBehaviorDocument::default();
        assert!(doc.set(0, machine.clone()).is_err());
        doc.set(42, machine.clone()).unwrap();
        let encoded = doc.encode().unwrap();
        let decoded = SceneBehaviorDocument::decode(&encoded).unwrap();
        assert_eq!(decoded.encode().unwrap(), encoded);
        assert!(
            SceneBehaviorDocument::decode(&encoded.replace("object 42 ", "object 0 ")).is_err()
        );
        assert!(SceneBehaviorDocument::decode(
            &(encoded.clone() + &encoded[encoded.find("object ").unwrap()..])
        )
        .is_err());
        let machines = decoded
            .instantiate(&scene, SimulationLodConfig::default(), 1. / 60.)
            .unwrap();
        assert!(machines.tier(42).is_some());
        doc.set(99, machine).unwrap();
        assert!(doc.validate_scene(&scene).is_err());
    }

    #[test]
    fn scene_behavior_files_validate_before_replacing() {
        let scene = Scene::default();
        let root = std::env::temp_dir().join(format!(
            "gana-scene-behavior-file-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("scene.gana-behavior");
        let doc = SceneBehaviorDocument::default();
        doc.save(&path, &scene).unwrap();
        assert_eq!(
            SceneBehaviorDocument::load(&path, &scene)
                .unwrap()
                .encode()
                .unwrap(),
            doc.encode().unwrap()
        );
        let original = std::fs::read(&path).unwrap();
        let mut invalid = doc;
        invalid
            .set(
                9,
                BehaviorMachineDocument::new(
                    vec![MachineDocumentState {
                        name: "idle".into(),
                        behavior: BehaviorDocument::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
                    }],
                    vec![],
                    0,
                )
                .unwrap(),
            )
            .unwrap();
        assert!(invalid.save(&path, &scene).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn binding_remaps_are_atomic_and_support_object_copies() {
        let machine = BehaviorMachineDocument::new(
            vec![MachineDocumentState {
                name: "idle".into(),
                behavior: BehaviorDocument::new(vec![BehaviorNode::Wait(1.)]).unwrap(),
            }],
            vec![],
            0,
        )
        .unwrap();
        let mut doc = SceneBehaviorDocument::default();
        doc.set(1, machine).unwrap();
        doc.copy_binding(1, 2).unwrap();
        let original = doc.encode().unwrap();
        assert!(doc.remap_objects(&BTreeMap::from([(1, 2)])).is_err());
        assert_eq!(doc.encode().unwrap(), original);
        doc.remap_objects(&BTreeMap::from([(1, 2), (2, 1)]))
            .unwrap();
        assert_eq!(doc.bindings().keys().copied().collect::<Vec<_>>(), [1, 2]);
        assert!(doc.copy_binding(1, 2).is_err());
    }
}
