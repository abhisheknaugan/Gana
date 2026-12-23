use super::{BehaviorMachineLod, EntityBehaviorContext};
use crate::{BehaviorMachineCheckpoint, BehaviorStatus};
use std::{collections::BTreeMap, fmt::Write};

const HEADER: &str = "gana-behavior-lod-checkpoint 1";
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_MACHINES: usize = 4096;

struct Silent;
impl EntityBehaviorContext for Silent {
    fn condition(&mut self, _: u64, _: &str) -> bool {
        false
    }
    fn action(&mut self, _: u64, _: &str, _: f64) -> BehaviorStatus {
        BehaviorStatus::Failure
    }
}

impl BehaviorMachineLod {
    /// Save scheduler timing and each active machine. Host action effects are separate.
    pub fn encode_checkpoint(&self) -> Result<String, String> {
        if self.machines.len() > MAX_MACHINES {
            return Err("Behavior checkpoint has too many machines".into());
        }
        let scheduler = self.scheduler.encode_checkpoint()?;
        let mut text = format!("{HEADER}\nscheduler {}\n", scheduler.len());
        text.push_str(&scheduler);
        for (&id, machine) in &self.machines {
            let data = machine.checkpoint()?.encode();
            writeln!(&mut text, "machine {id} {}", data.len()).map_err(|e| e.to_string())?;
            text.push_str(&data);
            if text.len() > MAX_BYTES {
                return Err("Behavior checkpoint is too large".into());
            }
        }
        Ok(text)
    }

    /// Validate the complete checkpoint before cancelling current host actions.
    pub fn restore_checkpoint(
        &mut self,
        text: &str,
        context: &mut impl EntityBehaviorContext,
    ) -> Result<(), String> {
        if text.len() > MAX_BYTES {
            return Err("Behavior checkpoint is too large".into());
        }
        let normalized = text.replace("\r\n", "\n");
        let (header, mut rest) = normalized
            .split_once('\n')
            .ok_or("Invalid behavior checkpoint")?;
        if header != HEADER {
            return Err("Unsupported behavior checkpoint".into());
        }
        fn section<'a>(rest: &mut &'a str, label: &str) -> Result<&'a str, String> {
            let (line, tail) = rest
                .split_once('\n')
                .ok_or("Incomplete behavior checkpoint")?;
            let len: usize = line
                .strip_prefix(label)
                .and_then(|s| s.strip_prefix(' '))
                .ok_or("Invalid checkpoint section")?
                .parse()
                .map_err(|_| "Invalid checkpoint length")?;
            if !tail.is_char_boundary(len) {
                return Err("Invalid checkpoint length".into());
            }
            let (data, tail) = tail.split_at(len);
            *rest = tail;
            Ok(data)
        }
        let mut next = self.clone();
        next.scheduler
            .restore_checkpoint(section(&mut rest, "scheduler")?)?;
        let mut checkpoints = BTreeMap::new();
        while !rest.is_empty() {
            let (line, tail) = rest
                .split_once('\n')
                .ok_or("Incomplete machine checkpoint")?;
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["machine", id, len] = fields.as_slice() else {
                return Err("Invalid machine checkpoint".into());
            };
            let id: u64 = id.parse().map_err(|_| "Invalid machine ID")?;
            let len: usize = len.parse().map_err(|_| "Invalid machine length")?;
            if checkpoints.len() >= MAX_MACHINES
                || !tail.is_char_boundary(len)
                || checkpoints.contains_key(&id)
            {
                return Err("Invalid machine checkpoint".into());
            }
            let (data, tail) = tail.split_at(len);
            let checkpoint = BehaviorMachineCheckpoint::decode(data)?;
            let machine = next
                .machines
                .get_mut(&id)
                .ok_or("Unknown checkpoint entity")?;
            machine.restore(
                &checkpoint,
                &mut crate::behavior_lod::ScopedContext {
                    entity: id,
                    context: &mut Silent,
                },
            )?;
            checkpoints.insert(id, checkpoint);
            rest = tail;
        }
        if checkpoints.len() != self.machines.len() {
            return Err("Behavior checkpoint entity set differs".into());
        }
        for (&id, machine) in &mut self.machines {
            machine.reset(&mut crate::behavior_lod::ScopedContext {
                entity: id,
                context,
            });
        }
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BehaviorMachineState, BehaviorNode, BehaviorTree, SimulationLodConfig};

    #[derive(Default)]
    struct Host {
        aborted: Vec<u64>,
    }
    impl EntityBehaviorContext for Host {
        fn condition(&mut self, _: u64, _: &str) -> bool {
            false
        }
        fn action(&mut self, _: u64, _: &str, _: f64) -> BehaviorStatus {
            BehaviorStatus::Running
        }
        fn abort(&mut self, id: u64, _: &str) {
            self.aborted.push(id);
        }
    }

    #[test]
    fn machine_lod_checkpoint_restores_atomically_and_cancels_host_actions() {
        let mut lod = BehaviorMachineLod::new(SimulationLodConfig::default(), 1. / 60.).unwrap();
        for id in 1..=2 {
            let machine = crate::BehaviorMachine::new(
                vec![BehaviorMachineState {
                    name: "idle".into(),
                    tree: BehaviorTree::new(vec![BehaviorNode::Action("wait".into())]).unwrap(),
                }],
                vec![],
                0,
            )
            .unwrap();
            lod.insert(id, [0., 0.], machine).unwrap();
        }
        let mut host = Host::default();
        lod.tick([0., 0.], &mut host).unwrap();
        let checkpoint = lod.encode_checkpoint().unwrap();
        lod.tick([0., 0.], &mut host).unwrap();
        let before = lod.encode_checkpoint().unwrap();
        assert!(lod
            .restore_checkpoint(&checkpoint.replace("machine 2 ", "machine 9 "), &mut host)
            .is_err());
        assert_eq!(lod.encode_checkpoint().unwrap(), before);
        assert!(host.aborted.is_empty());
        lod.restore_checkpoint(&checkpoint, &mut host).unwrap();
        assert_eq!(host.aborted, [1, 2]);
        assert_eq!(lod.encode_checkpoint().unwrap(), checkpoint);
    }
}
