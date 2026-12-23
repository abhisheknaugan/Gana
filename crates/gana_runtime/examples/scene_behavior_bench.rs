//! Synthetic CPU comparison of scene behavior transform preparation.
use gana_core::{Scene, SceneObject, Transform};
use gana_runtime::{
    BehaviorMachine, BehaviorMachineLod, BehaviorMachineState, BehaviorNode, BehaviorStatus,
    BehaviorTree, EntityBehaviorContext, SceneBehaviorMachines, SimulationLodConfig,
};
use std::{collections::BTreeMap, hint::black_box, time::Instant};

struct Context;
impl EntityBehaviorContext for Context {
    fn condition(&mut self, _: u64, _: &str) -> bool {
        false
    }
    fn action(&mut self, _: u64, _: &str, _: f64) -> BehaviorStatus {
        BehaviorStatus::Running
    }
}

fn machine() -> Result<BehaviorMachine, String> {
    BehaviorMachine::new(
        vec![BehaviorMachineState {
            name: "idle".into(),
            tree: BehaviorTree::new(vec![BehaviorNode::Action("idle".into())])?,
        }],
        vec![],
        0,
    )
}

fn main() -> Result<(), String> {
    let objects = 10_000;
    let actors = 100;
    let frames = 120;
    let mut scene = Scene::default();
    for i in 0..objects {
        scene.objects.push(SceneObject {
            id: i as u64 + 1,
            parent: None,
            mesh: None,
            material: None,
            name: format!("object_{i}"),
            transform: Transform {
                position: [(i % 100) as f32, 0., (i / 100) as f32],
                ..Default::default()
            },
        });
    }
    let config = SimulationLodConfig {
        max_updates: actors,
        ..Default::default()
    };
    let mut baseline = BehaviorMachineLod::new(config, 1. / 60.)?;
    for i in 0..actors {
        baseline.insert(i as u64 + 1, [(i % 100) as f64, 0.], machine()?)?;
    }
    let mut cached = SceneBehaviorMachines::new(config, 1. / 60.)?;
    for i in 0..actors {
        cached.register(&scene, i as u64 + 1, machine()?)?;
    }
    // Warm the transform cache before measuring steady-state updates.
    cached.tick(&scene, [0., 0.], &mut Context)?;
    let start = Instant::now();
    let mut baseline_steps = 0;
    for _ in 0..frames {
        let world = scene.world_transforms()?;
        let positions: BTreeMap<_, _> = scene
            .objects
            .iter()
            .zip(world)
            .map(|(o, w)| {
                (
                    o.id,
                    [f64::from(w.translation[0]), f64::from(w.translation[2])],
                )
            })
            .collect();
        for i in 0..actors {
            let id = i as u64 + 1;
            baseline.move_entity(id, positions[&id])?;
        }
        baseline_steps += black_box(baseline.tick([0., 0.], &mut Context)?).len();
    }
    let baseline_ms = start.elapsed().as_secs_f64() * 1000. / frames as f64;
    let start = Instant::now();
    let mut cached_steps = 0;
    for _ in 0..frames {
        cached_steps += black_box(cached.tick(&scene, [0., 0.], &mut Context)?).len();
    }
    let cached_ms = start.elapsed().as_secs_f64() * 1000. / frames as f64;
    println!("objects={objects} actors={actors} frames={frames} baseline_steps={baseline_steps} cached_steps={cached_steps} baseline_ms={baseline_ms:.3} cached_ms={cached_ms:.3}");
    Ok(())
}
