//! Synthetic CPU benchmark for distance-scheduled behavior machines.
use gana_runtime::{
    BehaviorMachine, BehaviorMachineLod, BehaviorMachineState, BehaviorNode, BehaviorStatus,
    BehaviorTransition, BehaviorTree, EntityBehaviorContext, SimulationLodConfig,
};
use std::{hint::black_box, time::Instant};

struct Context {
    calls: usize,
}
impl EntityBehaviorContext for Context {
    fn condition(&mut self, _: u64, _: &str) -> bool {
        false
    }
    fn action(&mut self, _: u64, _: &str, _: f64) -> BehaviorStatus {
        self.calls += 1;
        BehaviorStatus::Running
    }
}
fn main() -> Result<(), String> {
    let entities = 1000;
    let frames = 600;
    for intervals in [[1, 1, 1], [1, 4, 16]] {
        let config = SimulationLodConfig {
            enter: [10., 30., 100.],
            exit: [12., 35., 110.],
            intervals,
            max_updates: entities,
        };
        let mut lod = BehaviorMachineLod::new(config, 1. / 60.)?;
        for i in 0..entities {
            let states = ["idle", "move"]
                .into_iter()
                .map(|name| {
                    Ok(BehaviorMachineState {
                        name: name.into(),
                        tree: BehaviorTree::new(vec![BehaviorNode::Action(name.into())])?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            let machine = BehaviorMachine::new(
                states,
                vec![BehaviorTransition {
                    from: 0,
                    to: 1,
                    condition: "ready".into(),
                    invert: false,
                }],
                0,
            )?;
            lod.insert(i as u64 + 1, [(i % 80) as f64, (i / 80) as f64], machine)?;
        }
        let mut context = Context { calls: 0 };
        let start = Instant::now();
        for _ in 0..frames {
            black_box(lod.tick(black_box([0., 0.]), &mut context)?);
        }
        println!(
            "intervals={intervals:?} entities={entities} frames={frames} actions={} mean_ms={:.3}",
            context.calls,
            start.elapsed().as_secs_f64() * 1000. / frames as f64
        );
    }
    Ok(())
}
