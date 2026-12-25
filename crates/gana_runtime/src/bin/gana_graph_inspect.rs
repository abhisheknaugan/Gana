//! Inspect visual graph reachability and optional scene behavior bindings.
use gana_core::{scene_io, Scene};
use gana_runtime::{Graph, GraphEvent, GraphState, Program, SceneBehaviorBundle};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::Path,
};

fn read_scene(path: &Path) -> Result<Scene, String> {
    if path.is_dir() {
        return scene_io::load_bundle(path);
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(scene_io::MAX_SCENE_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    scene_io::decode(&text)
}

fn trace_tick(
    program: &Program,
    tick: u32,
    breakpoints: &BTreeSet<u32>,
    max_steps: usize,
    out: &mut dyn Write,
) -> Result<(), String> {
    if !(1..=10_000).contains(&tick) {
        return Err("Trace tick must be between 1 and 10000".into());
    }
    if !(1..=1024).contains(&max_steps) {
        return Err("Trace step limit must be between 1 and 1024".into());
    }
    let mut state = GraphState::default();
    program.run(GraphEvent::Start, &mut state)?;
    for _ in 1..tick {
        program.run(GraphEvent::Tick, &mut state)?;
    }
    let mut debug = program.debug_session(GraphEvent::Tick, &state)?;
    let mut steps = 0;
    while let Some(node) = debug.next_node() {
        if steps == max_steps {
            writeln!(out, "Stopped at step limit {max_steps}, next node {node}")
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        if breakpoints.contains(&node) {
            writeln!(out, "Stopped before breakpoint {node}").map_err(|e| e.to_string())?;
            return Ok(());
        }
        let step = debug.step_traced()?.ok_or("Missing graph step")?;
        writeln!(
            out,
            "Node {node}, {:?}, inputs {:?}, next {:?}, emitted {:?}",
            step.kind, step.inputs, step.next, step.emitted
        )
        .map_err(|e| e.to_string())?;
        steps += 1;
    }
    let (state, signals) = debug.finish()?;
    writeln!(out, "Completed tick {}, signals {signals:?}", state.ticks())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_graph_inspect SCENE_OR_BUNDLE [BEHAVIOR_BUNDLE] [--trace-tick N] [--break NODE] [--max-steps N]";
    let mut args = std::env::args_os().skip(1);
    let scene_path = args.next().ok_or(USAGE)?;
    let mut behavior_path = None;
    let mut tick = None;
    let mut max_steps = None;
    let mut breakpoints = BTreeSet::new();
    while let Some(arg) = args.next() {
        if arg == "--trace-tick" && tick.is_none() {
            tick = Some(
                args.next()
                    .and_then(|n| n.to_str().and_then(|s| s.parse::<u32>().ok()))
                    .ok_or(USAGE)?,
            );
        } else if arg == "--max-steps" && max_steps.is_none() {
            max_steps = Some(
                args.next()
                    .and_then(|n| n.to_str().and_then(|s| s.parse::<usize>().ok()))
                    .filter(|n| (1..=1024).contains(n))
                    .ok_or(USAGE)?,
            );
        } else if arg == "--break" {
            let node = args
                .next()
                .and_then(|n| n.to_str().and_then(|s| s.parse::<u32>().ok()))
                .filter(|id| *id != 0)
                .ok_or(USAGE)?;
            if !breakpoints.insert(node) {
                return Err(USAGE.into());
            }
        } else if !arg.to_string_lossy().starts_with("--") && behavior_path.is_none() {
            behavior_path = Some(arg);
        } else {
            return Err(USAGE.into());
        }
    }
    if tick.is_none() && (!breakpoints.is_empty() || max_steps.is_some()) {
        return Err(USAGE.into());
    }
    let scene = read_scene(Path::new(&scene_path))?;
    let graph = Graph::decode(
        scene
            .visual_graph
            .as_deref()
            .ok_or("Scene has no visual graph")?,
    )?;
    graph.validate_scene_references(&scene)?;
    let analysis = graph.analyze()?;
    println!("Event roots: {:?}", analysis.event_roots);
    println!("Reachable nodes: {:?}", analysis.reachable_nodes);
    println!("Unused nodes: {:?}", analysis.unused_nodes);
    println!("Read slots: {:?}", analysis.read_slots);
    println!("Written slots: {:?}", analysis.written_slots);
    if let Some(path) = behavior_path {
        let bundle = SceneBehaviorBundle::load(Path::new(&path), &scene)?;
        let findings = bundle.graph_binding_findings(&scene)?;
        println!("Advisory binding findings: {}", findings.len());
        for finding in findings {
            println!("{finding:?}");
        }
    }
    if let Some(tick) = tick {
        trace_tick(
            &graph.compile()?,
            tick,
            &breakpoints,
            max_steps.unwrap_or(1024),
            &mut std::io::stdout().lock(),
        )?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Gana graph inspection: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gana_runtime::{ExecLink, ExecPort, GraphNode, NodeKind};

    #[test]
    fn trace_stops_before_breakpoint_and_bounds_tick_replay() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Tick,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(8),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            ..Default::default()
        }
        .compile()
        .unwrap();
        let mut output = Vec::new();
        trace_tick(&graph, 2, &BTreeSet::from([2]), 1024, &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Stopped before breakpoint 2"));
        assert!(!output.contains("Completed"));
        assert!(trace_tick(&graph, 0, &BTreeSet::new(), 1024, &mut Vec::new()).is_err());
        trace_tick(&graph, 3, &BTreeSet::new(), 1024, &mut Vec::new()).unwrap();
        let mut limited = Vec::new();
        trace_tick(&graph, 1, &BTreeSet::new(), 1, &mut limited).unwrap();
        let limited = String::from_utf8(limited).unwrap();
        assert!(limited.contains("Stopped at step limit 1, next node 2"));
        assert!(!limited.contains("Completed"));
        assert!(trace_tick(&graph, 1, &BTreeSet::new(), 0, &mut Vec::new()).is_err());
    }
}
