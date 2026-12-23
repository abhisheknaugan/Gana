use super::SceneBehaviorRuntime;
use crate::{SceneBehaviorGraphDocument, TimedBehaviorActions};
use std::{fmt::Write, io::Read, path::Path};

const HEADER: &str = "gana-scene-behavior-checkpoint 1";
const MAX_BYTES: usize = 80 * 1024 * 1024;

impl SceneBehaviorRuntime {
    /// Save machine and scheduler state with the runtime configuration it requires.
    /// Host effects, queued events and timed action progress are not included.
    pub fn encode_checkpoint(&self) -> Result<String, String> {
        let mut graph = SceneBehaviorGraphDocument::default();
        for (&entity, bindings) in &self.graph_bindings {
            graph.set(entity, bindings.clone())?;
        }
        let graph = graph.encode()?;
        let timed = self.timed_actions.clone().unwrap_or_default().encode();
        let machines = self.machines.encode_checkpoint()?;
        let mut text = format!("{HEADER}\nfixed {:016x}\n", self.fixed_seconds.to_bits());
        for (name, data) in [("graph", graph), ("timed", timed), ("machines", machines)] {
            writeln!(&mut text, "{name} {}", data.len()).map_err(|e| e.to_string())?;
            text.push_str(&data);
            if text.len() > MAX_BYTES {
                return Err("Scene behavior checkpoint is too large".into());
            }
        }
        Ok(text)
    }

    /// Restore only into a runtime with the same graph, timer and fixed-step settings.
    pub fn restore_checkpoint(&mut self, text: &str) -> Result<(), String> {
        if text.len() > MAX_BYTES {
            return Err("Scene behavior checkpoint is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let (header, mut rest) = normalized
            .split_once('\n')
            .ok_or("Invalid behavior checkpoint")?;
        if header != HEADER {
            return Err("Unsupported scene behavior checkpoint".into());
        }
        let (fixed, tail) = rest
            .split_once('\n')
            .ok_or("Incomplete behavior checkpoint")?;
        let bits = u64::from_str_radix(
            fixed.strip_prefix("fixed ").ok_or("Invalid fixed step")?,
            16,
        )
        .map_err(|_| "Invalid fixed step")?;
        if bits != self.fixed_seconds.to_bits() {
            return Err("Behavior checkpoint fixed step differs".into());
        }
        rest = tail;
        fn section<'a>(rest: &mut &'a str, label: &str) -> Result<&'a str, String> {
            let (line, tail) = rest
                .split_once('\n')
                .ok_or("Incomplete behavior checkpoint")?;
            let len: usize = line
                .strip_prefix(label)
                .and_then(|s| s.strip_prefix(' '))
                .ok_or("Invalid behavior checkpoint section")?
                .parse()
                .map_err(|_| "Invalid section length")?;
            if !tail.is_char_boundary(len) {
                return Err("Invalid section length".into());
            }
            let (data, tail) = tail.split_at(len);
            *rest = tail;
            Ok(data)
        }
        let graph = SceneBehaviorGraphDocument::decode(section(&mut rest, "graph")?)?;
        let timed = TimedBehaviorActions::decode(section(&mut rest, "timed")?)?;
        let machines = section(&mut rest, "machines")?;
        if !rest.is_empty() {
            return Err("Unexpected behavior checkpoint data".into());
        }
        let mut current_graph = SceneBehaviorGraphDocument::default();
        for (&entity, bindings) in &self.graph_bindings {
            current_graph.set(entity, bindings.clone())?;
        }
        if graph.encode()? != current_graph.encode()?
            || timed.encode() != self.timed_actions.clone().unwrap_or_default().encode()
        {
            return Err("Behavior checkpoint configuration differs".into());
        }
        self.machines
            .restore_checkpoint(machines, &mut self.mailbox)?;
        if let Some(actions) = &mut self.timed_actions {
            actions.clear_running();
        }
        Ok(())
    }

    pub fn save_checkpoint(&self, path: &Path) -> Result<(), String> {
        gana_core::scene_io::save_text(path, &self.encode_checkpoint()?)
    }

    pub fn load_checkpoint(&mut self, path: &Path) -> Result<(), String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        self.restore_checkpoint(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorDocument, BehaviorMachineDocument, BehaviorNode, GraphBehaviorBindings,
        GraphComparison, MachineDocumentState, SceneBehaviorDocument, SimulationLodConfig,
    };
    use gana_core::{Scene, SceneObject, Transform};

    #[test]
    fn scene_checkpoint_checks_configuration_before_restoring() {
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
        let mut doc = SceneBehaviorDocument::default();
        doc.set(1, machine).unwrap();
        let mut runtime =
            SceneBehaviorRuntime::new(&doc, &scene, SimulationLodConfig::default(), 1. / 60., 16)
                .unwrap();
        runtime.tick(&scene, [0., 0.], None).unwrap();
        let saved = runtime.encode_checkpoint().unwrap();
        let path =
            std::env::temp_dir().join(format!("gana-scene-checkpoint-{}.txt", std::process::id()));
        runtime.save_checkpoint(&path).unwrap();
        runtime.tick(&scene, [0., 0.], None).unwrap();
        runtime.load_checkpoint(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(runtime.encode_checkpoint().unwrap(), saved);
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("ready", 0, GraphComparison::Equal, 1.)
            .unwrap();
        runtime.bind_graph(1, bindings).unwrap();
        let before = runtime.encode_checkpoint().unwrap();
        assert!(runtime.restore_checkpoint(&saved).is_err());
        assert_eq!(runtime.encode_checkpoint().unwrap(), before);
        assert!(runtime
            .restore_checkpoint(&saved[..saved.len() - 1])
            .is_err());
    }
}
