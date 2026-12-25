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
    watches: &BTreeSet<u32>,
    out: &mut dyn Write,
) -> Result<(), String> {
    if !(1..=10_000).contains(&tick) {
        return Err("Trace tick must be between 1 and 10000".into());
    }
    let mut state = GraphState::default();
    program.run(GraphEvent::Start, &mut state)?;
    for _ in 1..tick {
        program.run(GraphEvent::Tick, &mut state)?;
    }
    trace_event(
        program,
        GraphEvent::Tick,
        &state,
        breakpoints,
        max_steps,
        watches,
        out,
    )
}

fn trace_event(
    program: &Program,
    event: GraphEvent,
    state: &GraphState,
    breakpoints: &BTreeSet<u32>,
    max_steps: usize,
    watches: &BTreeSet<u32>,
    out: &mut dyn Write,
) -> Result<(), String> {
    if !(1..=1024).contains(&max_steps) {
        return Err("Trace step limit must be between 1 and 1024".into());
    }
    let mut debug = program.debug_session(event, state)?;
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
        if !watches.is_empty() {
            let probes: Vec<_> = watches.iter().copied().collect();
            for probe in debug.inspect_values(&probes)? {
                writeln!(out, "Watch {}: {:?}", probe.node, probe.value)
                    .map_err(|e| e.to_string())?;
            }
        }
        let step = debug.step_traced()?.ok_or("Missing graph step")?;
        writeln!(
            out,
            "Node {node}, {:?}, inputs {:?}, next {:?}, emitted {:?}, change {:?}",
            step.kind, step.inputs, step.next, step.emitted, step.change
        )
        .map_err(|e| e.to_string())?;
        steps += 1;
    }
    let (state, signals) = debug.finish()?;
    writeln!(
        out,
        "Completed event {event:?}, tick {}, signals {signals:?}",
        state.ticks()
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn parse_event(text: &str) -> Result<GraphEvent, String> {
    match text {
        "start" => Ok(GraphEvent::Start),
        "interact" => Ok(GraphEvent::Interact),
        _ => {
            let (kind, id) = text.split_once(':').ok_or("Invalid trace event")?;
            let id = id
                .parse::<u64>()
                .ok()
                .filter(|id| *id != 0)
                .ok_or("Invalid trace event ID")?;
            match kind {
                "object" => Ok(GraphEvent::InteractObject(id)),
                "ui" => Ok(GraphEvent::UiClick(id)),
                "marker" => Ok(GraphEvent::CinematicMarker(id)),
                _ => Err("Invalid trace event".into()),
            }
        }
    }
}

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_graph_inspect SCENE_OR_BUNDLE [BEHAVIOR_BUNDLE] [--trace-tick N | --trace-event start|interact|object:ID|ui:ID|marker:ID] [--break NODE] [--watch NODE] [--max-steps N]";
    let mut args = std::env::args_os().skip(1);
    let scene_path = args.next().ok_or(USAGE)?;
    let mut behavior_path = None;
    let mut tick = None;
    let mut event = None;
    let mut max_steps = None;
    let mut breakpoints = BTreeSet::new();
    let mut watches = BTreeSet::new();
    while let Some(arg) = args.next() {
        if arg == "--trace-tick" && tick.is_none() && event.is_none() {
            tick = Some(
                args.next()
                    .and_then(|n| n.to_str().and_then(|s| s.parse::<u32>().ok()))
                    .ok_or(USAGE)?,
            );
        } else if arg == "--trace-event" && tick.is_none() && event.is_none() {
            event = Some(parse_event(
                args.next()
                    .and_then(|s| s.to_str().map(str::to_owned))
                    .as_deref()
                    .ok_or(USAGE)?,
            )?);
        } else if arg == "--max-steps" && max_steps.is_none() {
            max_steps = Some(
                args.next()
                    .and_then(|n| n.to_str().and_then(|s| s.parse::<usize>().ok()))
                    .filter(|n| (1..=1024).contains(n))
                    .ok_or(USAGE)?,
            );
        } else if arg == "--watch" {
            let node = args
                .next()
                .and_then(|n| n.to_str().and_then(|s| s.parse::<u32>().ok()))
                .filter(|id| *id != 0)
                .ok_or(USAGE)?;
            if watches.len() >= gana_runtime::MAX_GRAPH_NODES || !watches.insert(node) {
                return Err(USAGE.into());
            }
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
    if tick.is_none()
        && event.is_none()
        && (!breakpoints.is_empty() || !watches.is_empty() || max_steps.is_some())
    {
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
            &watches,
            &mut std::io::stdout().lock(),
        )?;
    }
    if let Some(event) = event {
        let program = graph.compile()?;
        let mut state = GraphState::default();
        if event != GraphEvent::Start {
            program.run(GraphEvent::Start, &mut state)?;
        }
        trace_event(
            &program,
            event,
            &state,
            &breakpoints,
            max_steps.unwrap_or(1024),
            &watches,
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
    use gana_runtime::{DataLink, ExecLink, ExecPort, GraphNode, NodeKind};

    #[test]
    fn watches_follow_staged_values_without_interrupting_execution() {
        let program = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Number(7.),
                NodeKind::SetNumber(0),
                NodeKind::GetNumber(0),
                NodeKind::Emit(9),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: [(1, 3), (3, 5)]
                .into_iter()
                .map(|(from, to)| ExecLink {
                    from,
                    to,
                    port: ExecPort::Next,
                })
                .collect(),
            data: vec![DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        }
        .compile()
        .unwrap();
        let state = GraphState::default();
        let mut output = Vec::new();
        trace_event(
            &program,
            GraphEvent::Start,
            &state,
            &BTreeSet::new(),
            10,
            &BTreeSet::from([4, 99]),
            &mut output,
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Watch 4: Ok(Number(0.0))"));
        assert!(output.contains("Watch 4: Ok(Number(7.0))"));
        assert!(output.contains("Watch 99: Err("));
        assert!(output.contains("Completed event Start"));
        assert_eq!(state.number(0), Some(0.));
    }

    #[test]
    fn trace_named_events_select_only_matching_roots() {
        assert_eq!(
            parse_event("object:42").unwrap(),
            GraphEvent::InteractObject(42)
        );
        assert_eq!(parse_event("ui:7").unwrap(), GraphEvent::UiClick(7));
        assert_eq!(
            parse_event("marker:8").unwrap(),
            GraphEvent::CinematicMarker(8)
        );
        assert!(parse_event("object:0").is_err());
        assert!(parse_event("unknown:7").is_err());
        let program = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::UiClick(7),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(11),
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::UiClick(8),
                },
                GraphNode {
                    id: 4,
                    kind: NodeKind::Emit(12),
                },
            ],
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 2,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 4,
                },
            ],
            ..Default::default()
        }
        .compile()
        .unwrap();
        let mut output = Vec::new();
        trace_event(
            &program,
            parse_event("ui:7").unwrap(),
            &GraphState::default(),
            &BTreeSet::new(),
            10,
            &BTreeSet::new(),
            &mut output,
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("emitted Some(11)"));
        assert!(!output.contains("emitted Some(12)"));
    }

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
        trace_tick(
            &graph,
            2,
            &BTreeSet::from([2]),
            1024,
            &BTreeSet::new(),
            &mut output,
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Stopped before breakpoint 2"));
        assert!(!output.contains("Completed"));
        assert!(trace_tick(
            &graph,
            0,
            &BTreeSet::new(),
            1024,
            &BTreeSet::new(),
            &mut Vec::new()
        )
        .is_err());
        trace_tick(
            &graph,
            3,
            &BTreeSet::new(),
            1024,
            &BTreeSet::new(),
            &mut Vec::new(),
        )
        .unwrap();
        let mut limited = Vec::new();
        trace_tick(
            &graph,
            1,
            &BTreeSet::new(),
            1,
            &BTreeSet::new(),
            &mut limited,
        )
        .unwrap();
        let limited = String::from_utf8(limited).unwrap();
        assert!(limited.contains("Stopped at step limit 1, next node 2"));
        assert!(!limited.contains("Completed"));
        assert!(trace_tick(
            &graph,
            1,
            &BTreeSet::new(),
            0,
            &BTreeSet::new(),
            &mut Vec::new()
        )
        .is_err());
    }
}
