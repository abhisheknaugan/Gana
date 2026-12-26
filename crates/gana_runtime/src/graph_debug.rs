//! Resumable execution for the same graph VM used by play sessions.
use super::{ExecPort, GraphEvent, GraphState, NodeKind, Program, Value};
use std::collections::{btree_map, BTreeMap, BTreeSet};

const EXECUTION_BUDGET: usize = 1024;

/// Why bounded debugger execution stopped. Breakpoints stop before execution.
#[derive(Debug, PartialEq, Eq)]
pub enum GraphDebugStop {
    Breakpoint(u32),
    StepLimit,
    Complete,
}

/// One successfully executed node in a staged graph event.
#[derive(Debug, PartialEq)]
pub struct GraphDebugStep {
    pub node: u32,
    pub kind: NodeKind,
    pub inputs: Vec<Value>,
    pub next: Option<u32>,
    pub emitted: Option<u32>,
    pub tick: u64,
    pub change: Option<GraphDebugChange>,
}

/// A value stored by an action. Visibility values are explicit overrides.
#[derive(Debug, PartialEq)]
pub enum GraphDebugValue {
    Number(f32),
    OptionalNumber(Option<f32>),
    Visibility(Option<bool>),
    Locale(Option<u64>),
    Cinematic(bool),
}

#[derive(Debug, PartialEq)]
pub struct GraphDebugChange {
    pub before: GraphDebugValue,
    pub after: GraphDebugValue,
}

fn action_value(kind: NodeKind, state: &GraphState) -> Option<GraphDebugValue> {
    match kind {
        NodeKind::SetNumber(slot) => state.number(slot).map(GraphDebugValue::Number),
        NodeKind::SetSunIntensity => Some(GraphDebugValue::OptionalNumber(state.sun_intensity)),
        NodeKind::SetVisible(id) => Some(GraphDebugValue::Visibility(
            state.visibility.get(&id).copied(),
        )),
        NodeKind::SetUiVisible(id) => Some(GraphDebugValue::Visibility(
            state.ui_visibility.get(&id).copied(),
        )),
        NodeKind::SetLocale(_) => Some(GraphDebugValue::Locale(state.locale_requested)),
        NodeKind::PlaySceneCinematic => Some(GraphDebugValue::Cinematic(state.cinematic_requested)),
        _ => None,
    }
}

/// A read-only data probe, including errors local to this node.
#[derive(Debug, PartialEq)]
pub struct GraphDebugProbe {
    pub node: u32,
    pub value: Result<Value, String>,
}

/// A staged graph event. Inspect or step it without modifying the caller's state.
/// Dropping the session discards all staged changes and signals.
pub struct GraphDebugSession<'a> {
    program: &'a Program,
    state: GraphState,
    roots: btree_map::Iter<'a, u32, NodeKind>,
    event: GraphEvent,
    next: Option<u32>,
    signals: Vec<u32>,
    remaining: usize,
    failed: bool,
}

impl Program {
    /// Begin an event in a private state snapshot. Tick advancement is staged too.
    pub fn debug_session(
        &self,
        event: GraphEvent,
        state: &GraphState,
    ) -> Result<GraphDebugSession<'_>, String> {
        let mut state = state.clone();
        if event == GraphEvent::Tick {
            state.ticks = state
                .ticks
                .checked_add(1)
                .ok_or("Graph tick count overflow")?;
        }
        let mut roots = self.nodes.iter();
        let next = next_root(&mut roots, event);
        Ok(GraphDebugSession {
            program: self,
            state,
            roots,
            event,
            next,
            signals: Vec::new(),
            remaining: EXECUTION_BUDGET,
            failed: false,
        })
    }
}

fn next_root(roots: &mut btree_map::Iter<'_, u32, NodeKind>, event: GraphEvent) -> Option<u32> {
    roots.find_map(|(&id, &kind)| {
        let matches = match (event, kind) {
            (GraphEvent::Start, NodeKind::Start)
            | (GraphEvent::Tick, NodeKind::Tick)
            | (GraphEvent::Interact, NodeKind::Interact)
            | (GraphEvent::CinematicMarker(_), NodeKind::CinematicMarker) => true,
            (GraphEvent::CinematicMarker(a), NodeKind::NamedCinematicMarker(b))
            | (GraphEvent::InteractObject(a), NodeKind::InteractObject(b))
            | (GraphEvent::UiClick(a), NodeKind::UiClick(b)) => a == b,
            _ => false,
        };
        matches.then_some(id)
    })
}

impl GraphDebugSession<'_> {
    /// Evaluate a pure data node against the staged state. This never executes
    /// an action node or changes the debug session.
    pub fn inspect_value(&self, node: u32) -> Result<Value, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        if self
            .program
            .nodes
            .get(&node)
            .and_then(|kind| kind.output())
            .is_none()
        {
            return Err(format!("Graph node {node} has no data output"));
        }
        self.program
            .evaluate(node, &self.state, &mut BTreeMap::new())
    }

    /// Probe several data nodes in order, sharing evaluated dependencies.
    /// Individual invalid or failing probes are reported without changing the session.
    pub fn inspect_values(&self, nodes: &[u32]) -> Result<Vec<GraphDebugProbe>, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        if nodes.len() > super::MAX_GRAPH_NODES {
            return Err("Too many graph probes".into());
        }
        let mut seen = BTreeSet::new();
        if nodes.iter().any(|&node| !seen.insert(node)) {
            return Err("Duplicate graph probe".into());
        }
        let mut cache = BTreeMap::new();
        Ok(nodes
            .iter()
            .map(|&node| {
                let result = if self
                    .program
                    .nodes
                    .get(&node)
                    .and_then(|kind| kind.output())
                    .is_none()
                {
                    Err(format!("Graph node {node} has no data output"))
                } else {
                    self.program.evaluate(node, &self.state, &mut cache)
                };
                GraphDebugProbe {
                    node,
                    value: result,
                }
            })
            .collect())
    }

    /// Evaluate the inputs of an authored node in port order. Values reflect
    /// the current staged state, so they can change after each step.
    pub fn inspect_inputs(&self, node: u32) -> Result<Vec<Value>, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        let kind = self.program.nodes.get(&node).ok_or("Missing graph node")?;
        let mut cache = BTreeMap::new();
        (0..kind.inputs().len())
            .map(|input| {
                let source = self.program.data[&(node, input as u8)];
                self.program.evaluate(source, &self.state, &mut cache)
            })
            .collect()
    }

    /// Advance at most `max_steps` nodes, stopping before a breakpoint. Call
    /// `step` to pass a breakpoint before continuing with the same set.
    pub fn run_until_breakpoint(
        &mut self,
        breakpoints: &BTreeSet<u32>,
        max_steps: usize,
    ) -> Result<GraphDebugStop, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        for _ in 0..max_steps {
            let Some(node) = self.next else {
                return Ok(GraphDebugStop::Complete);
            };
            if breakpoints.contains(&node) {
                return Ok(GraphDebugStop::Breakpoint(node));
            }
            self.step()?;
        }
        Ok(if self.next.is_none() {
            GraphDebugStop::Complete
        } else {
            GraphDebugStop::StepLimit
        })
    }

    /// The next execution node, suitable for checking a breakpoint before step.
    pub fn next_node(&self) -> Option<u32> {
        if self.failed {
            None
        } else {
            self.next
        }
    }

    /// Read the staged state. It is not installed in the caller's state.
    pub fn state(&self) -> &GraphState {
        &self.state
    }

    /// Execute one node and report its inputs and resulting control flow.
    /// The trace is returned only after the step succeeds.
    pub fn step_traced(&mut self) -> Result<Option<GraphDebugStep>, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        let Some(node) = self.next else {
            return Ok(None);
        };
        let inputs = match self.inspect_inputs(node) {
            Ok(inputs) => inputs,
            Err(error) => {
                self.failed = true;
                return Err(error);
            }
        };
        let kind = self.program.nodes[&node];
        let before = action_value(kind, &self.state);
        let signals_before = self.signals.len();
        self.step()?;
        let change = before.and_then(|before| {
            let after = action_value(kind, &self.state)?;
            (before != after).then_some(GraphDebugChange { before, after })
        });
        Ok(Some(GraphDebugStep {
            node,
            kind,
            inputs,
            next: self.next,
            emitted: self.signals.get(signals_before).copied(),
            tick: self.state.ticks,
            change,
        }))
    }

    /// Execute one node. Errors permanently invalidate this session.
    pub fn step(&mut self) -> Result<Option<u32>, String> {
        if self.failed {
            return Err("Graph debug session failed".into());
        }
        let Some(id) = self.next else {
            return Ok(None);
        };
        self.failed = true;
        if self.remaining == 0 {
            return Err("Graph execution budget exceeded".into());
        }
        self.remaining -= 1;
        let mut port = ExecPort::Next;
        let mut cache = BTreeMap::new();
        let mut stop = false;
        match self.program.nodes[&id] {
            NodeKind::SetNumber(slot) => {
                let Value::Number(value) =
                    self.program
                        .evaluate(self.program.data[&(id, 0)], &self.state, &mut cache)?
                else {
                    return Err("Expected number".into());
                };
                self.state.set_number(slot, value)?;
            }
            NodeKind::SetVisible(object) => {
                let Value::Bool(value) =
                    self.program
                        .evaluate(self.program.data[&(id, 0)], &self.state, &mut cache)?
                else {
                    return Err("Expected boolean".into());
                };
                self.state.visibility.insert(object, value);
            }
            NodeKind::SetSunIntensity => {
                let Value::Number(value) =
                    self.program
                        .evaluate(self.program.data[&(id, 0)], &self.state, &mut cache)?
                else {
                    return Err("Expected number".into());
                };
                self.state.sun_intensity = Some(value.clamp(0., 8.));
            }
            NodeKind::SetUiVisible(node) => {
                let Value::Bool(value) =
                    self.program
                        .evaluate(self.program.data[&(id, 0)], &self.state, &mut cache)?
                else {
                    return Err("Expected boolean".into());
                };
                self.state.ui_visibility.insert(node, value);
            }
            NodeKind::Branch => {
                let Value::Bool(value) =
                    self.program
                        .evaluate(self.program.data[&(id, 0)], &self.state, &mut cache)?
                else {
                    return Err("Expected boolean".into());
                };
                port = if value {
                    ExecPort::True
                } else {
                    ExecPort::False
                };
            }
            NodeKind::SetLocale(id) => self.state.locale_requested = Some(id),
            NodeKind::PlaySceneCinematic => self.state.cinematic_requested = true,
            NodeKind::Emit(signal) => self.signals.push(signal),
            NodeKind::EveryTicks(period) => {
                stop = self.state.ticks == 0 || !self.state.ticks.is_multiple_of(u64::from(period));
            }
            NodeKind::AfterTicks(tick) => stop = self.state.ticks < u64::from(tick),
            _ => {}
        }
        self.next = if stop {
            None
        } else {
            self.program.exec.get(&(id, port)).copied()
        }
        .or_else(|| next_root(&mut self.roots, self.event));
        self.failed = false;
        Ok(Some(id))
    }

    /// Return the staged result only after all matching roots have completed.
    pub fn finish(self) -> Result<(GraphState, Vec<u32>), String> {
        if self.failed || self.next.is_some() {
            return Err("Graph debug session is incomplete or failed".into());
        }
        Ok((self.state, self.signals))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DataLink, ExecLink, Graph, GraphNode};
    use super::*;

    fn program(divisor: f32) -> Program {
        Graph {
            nodes: [
                NodeKind::Tick,
                NodeKind::Number(6.0),
                NodeKind::SetNumber(0),
                NodeKind::Number(divisor),
                NodeKind::Divide,
                NodeKind::SetNumber(1),
                NodeKind::Emit(42),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: [(1, 3), (3, 6), (6, 7)]
                .into_iter()
                .map(|(from, to)| ExecLink {
                    from,
                    to,
                    port: ExecPort::Next,
                })
                .collect(),
            data: [(2, 3, 0), (2, 5, 0), (4, 5, 1), (5, 6, 0)]
                .into_iter()
                .map(|(from, to, input)| DataLink { from, to, input })
                .collect(),
        }
        .compile()
        .unwrap()
    }

    #[test]
    fn stepping_matches_normal_execution_and_keeps_state_staged() {
        let program = program(2.0);
        let original = GraphState::default();
        let mut debug = program.debug_session(GraphEvent::Tick, &original).unwrap();
        assert_eq!(debug.next_node(), Some(1));
        assert_eq!(debug.step().unwrap(), Some(1));
        assert_eq!(debug.step().unwrap(), Some(3));
        assert_eq!(debug.state().number(0), Some(6.0));
        assert_eq!(original.number(0), Some(0.0));
        assert_eq!(debug.next_node(), Some(6));
        while debug.step().unwrap().is_some() {}
        let (result, signals) = debug.finish().unwrap();
        let mut normal = original;
        assert_eq!(program.run(GraphEvent::Tick, &mut normal).unwrap(), signals);
        assert_eq!(normal, result);
        assert_eq!(signals, vec![42]);
    }

    #[test]
    fn traced_steps_report_inputs_branches_and_signals_without_committing() {
        let good = program(2.0);
        let original = GraphState::default();
        let mut debug = good.debug_session(GraphEvent::Tick, &original).unwrap();
        let root = debug.step_traced().unwrap().unwrap();
        assert_eq!(root.node, 1);
        assert_eq!(root.next, Some(3));
        assert_eq!(root.tick, 1);
        let assignment = debug.step_traced().unwrap().unwrap();
        assert_eq!(assignment.inputs, vec![Value::Number(6.)]);
        assert_eq!(assignment.next, Some(6));
        debug.step_traced().unwrap();
        let signal = debug.step_traced().unwrap().unwrap();
        assert_eq!(signal.emitted, Some(42));
        assert_eq!(signal.next, None);
        assert!(debug.step_traced().unwrap().is_none());
        assert_eq!(original, GraphState::default());
        assert_eq!(debug.finish().unwrap().1, vec![42]);

        let broken = program(0.0);
        let mut debug = broken.debug_session(GraphEvent::Tick, &original).unwrap();
        debug.step_traced().unwrap();
        debug.step_traced().unwrap();
        assert!(debug
            .step_traced()
            .unwrap_err()
            .contains("division by zero"));
        assert!(debug.finish().is_err());
    }

    #[test]
    fn traced_branch_reports_the_taken_edge() {
        let program = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Bool(false),
                NodeKind::Branch,
                NodeKind::Emit(1),
                NodeKind::Emit(2),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 3,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::True,
                    to: 4,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::False,
                    to: 5,
                },
            ],
            data: vec![DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        }
        .compile()
        .unwrap();
        let mut debug = program
            .debug_session(GraphEvent::Start, &GraphState::default())
            .unwrap();
        debug.step_traced().unwrap();
        let branch = debug.step_traced().unwrap().unwrap();
        assert_eq!(branch.inputs, vec![Value::Bool(false)]);
        assert_eq!(branch.next, Some(5));
        assert_eq!(debug.step_traced().unwrap().unwrap().emitted, Some(2));
        assert_eq!(debug.finish().unwrap().1, vec![2]);
    }

    #[test]
    fn traced_actions_report_only_changed_values() {
        let program = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Number(7.),
                NodeKind::SetNumber(0),
                NodeKind::SetNumber(0),
                NodeKind::Bool(false),
                NodeKind::SetVisible(10),
                NodeKind::SetUiVisible(20),
                NodeKind::SetLocale(30),
                NodeKind::PlaySceneCinematic,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| GraphNode {
                id: i as u32 + 1,
                kind,
            })
            .collect(),
            exec: [(1, 3), (3, 4), (4, 6), (6, 7), (7, 8), (8, 9)]
                .into_iter()
                .map(|(from, to)| ExecLink {
                    from,
                    to,
                    port: ExecPort::Next,
                })
                .collect(),
            data: [(2, 3), (2, 4), (5, 6), (5, 7)]
                .into_iter()
                .map(|(from, to)| DataLink { from, to, input: 0 })
                .collect(),
        }
        .compile()
        .unwrap();
        let state = GraphState::default();
        let mut debug = program.debug_session(GraphEvent::Start, &state).unwrap();
        assert!(debug.step_traced().unwrap().unwrap().change.is_none());
        let changes: Vec<_> = (0..6)
            .map(|_| debug.step_traced().unwrap().unwrap().change)
            .collect();
        assert_eq!(
            changes[0],
            Some(GraphDebugChange {
                before: GraphDebugValue::Number(0.),
                after: GraphDebugValue::Number(7.)
            })
        );
        assert!(changes[1].is_none());
        assert_eq!(
            changes[2],
            Some(GraphDebugChange {
                before: GraphDebugValue::Visibility(None),
                after: GraphDebugValue::Visibility(Some(false))
            })
        );
        assert_eq!(
            changes[3],
            Some(GraphDebugChange {
                before: GraphDebugValue::Visibility(None),
                after: GraphDebugValue::Visibility(Some(false))
            })
        );
        assert_eq!(
            changes[4],
            Some(GraphDebugChange {
                before: GraphDebugValue::Locale(None),
                after: GraphDebugValue::Locale(Some(30))
            })
        );
        assert_eq!(
            changes[5],
            Some(GraphDebugChange {
                before: GraphDebugValue::Cinematic(false),
                after: GraphDebugValue::Cinematic(true)
            })
        );
        assert_eq!(state, GraphState::default());
        debug.finish().unwrap();
    }

    #[test]
    fn data_probes_read_staged_values_without_executing_actions() {
        let program = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Number(7.0),
                NodeKind::SetNumber(0),
                NodeKind::GetNumber(0),
                NodeKind::SetNumber(1),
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
            data: [(2, 3), (4, 5)]
                .into_iter()
                .map(|(from, to)| DataLink { from, to, input: 0 })
                .collect(),
        }
        .compile()
        .unwrap();
        let mut debug = program
            .debug_session(GraphEvent::Start, &GraphState::default())
            .unwrap();
        assert_eq!(debug.inspect_value(4).unwrap(), Value::Number(0.0));
        let probes = debug.inspect_values(&[4, 3, 2]).unwrap();
        assert_eq!(probes[0].value, Ok(Value::Number(0.0)));
        assert!(probes[1].value.is_err());
        assert_eq!(probes[2].value, Ok(Value::Number(7.0)));
        assert!(debug.inspect_values(&[4, 4]).is_err());
        assert_eq!(debug.inspect_inputs(5).unwrap(), vec![Value::Number(0.0)]);
        assert!(debug.inspect_value(3).is_err());
        assert!(debug.inspect_inputs(99).is_err());
        debug.step().unwrap();
        debug.step().unwrap();
        assert_eq!(debug.inspect_inputs(5).unwrap(), vec![Value::Number(7.0)]);
        assert_eq!(
            debug.inspect_values(&[4]).unwrap()[0].value,
            Ok(Value::Number(7.0))
        );
        assert_eq!(debug.state().number(1), Some(0.0));
        debug.step().unwrap();
        assert_eq!(debug.finish().unwrap().0.number(1), Some(7.0));
    }

    #[test]
    fn incomplete_and_failed_debug_sessions_cannot_commit() {
        let program = program(0.0);
        let original = GraphState::default();
        assert!(program
            .debug_session(GraphEvent::Tick, &original)
            .unwrap()
            .finish()
            .is_err());
        let mut debug = program.debug_session(GraphEvent::Tick, &original).unwrap();
        debug.step().unwrap();
        debug.step().unwrap();
        assert!(debug.step().unwrap_err().contains("division by zero"));
        assert!(debug.step().is_err());
        assert!(debug.finish().is_err());
        assert_eq!(original, GraphState::default());
    }

    #[test]
    fn breakpoints_stop_before_execution_and_respect_step_limits() {
        let program = program(2.0);
        let mut debug = program
            .debug_session(GraphEvent::Tick, &GraphState::default())
            .unwrap();
        let breakpoints = BTreeSet::from([3, 7]);
        assert_eq!(
            debug.run_until_breakpoint(&breakpoints, 0).unwrap(),
            GraphDebugStop::StepLimit
        );
        assert_eq!(
            debug.run_until_breakpoint(&breakpoints, 10).unwrap(),
            GraphDebugStop::Breakpoint(3)
        );
        assert_eq!(debug.state().number(0), Some(0.0));
        debug.step().unwrap();
        assert_eq!(
            debug.run_until_breakpoint(&breakpoints, 1).unwrap(),
            GraphDebugStop::StepLimit
        );
        assert_eq!(
            debug.run_until_breakpoint(&breakpoints, 10).unwrap(),
            GraphDebugStop::Breakpoint(7)
        );
        debug.step().unwrap();
        assert_eq!(
            debug.run_until_breakpoint(&breakpoints, 10).unwrap(),
            GraphDebugStop::Complete
        );
        assert_eq!(debug.finish().unwrap().1, vec![42]);
    }

    #[test]
    fn shared_paths_cannot_bypass_event_execution_budget() {
        let mut nodes = Vec::new();
        let mut exec = Vec::new();
        for id in 1..=5 {
            nodes.push(GraphNode {
                id,
                kind: NodeKind::Start,
            });
            exec.push(ExecLink {
                from: id,
                port: ExecPort::Next,
                to: 6,
            });
        }
        for id in 6..=255 {
            nodes.push(GraphNode {
                id,
                kind: NodeKind::Emit(id),
            });
            if id < 255 {
                exec.push(ExecLink {
                    from: id,
                    port: ExecPort::Next,
                    to: id + 1,
                });
            }
        }
        let program = Graph {
            nodes,
            exec,
            data: vec![],
        }
        .compile()
        .unwrap();
        let original = GraphState::default();
        let mut state = original.clone();
        assert!(program
            .run(GraphEvent::Start, &mut state)
            .unwrap_err()
            .contains("budget"));
        assert_eq!(state, original);
        let mut debug = program.debug_session(GraphEvent::Start, &state).unwrap();
        assert!(debug
            .run_until_breakpoint(&BTreeSet::new(), 2000)
            .unwrap_err()
            .contains("budget"));
        assert!(debug.finish().is_err());
    }

    #[test]
    #[ignore = "Synthetic graph timing, run explicitly with --release --ignored --nocapture"]
    fn benchmark_graph_event_and_stepping() {
        use std::{hint::black_box, time::Instant};
        let program = program(2.0);
        const EVENTS: usize = 50_000;
        let start = Instant::now();
        let mut state = GraphState::default();
        for _ in 0..EVENTS {
            black_box(program.run(GraphEvent::Tick, &mut state).unwrap());
        }
        let normal = start.elapsed();
        let start = Instant::now();
        let mut state = GraphState::default();
        for _ in 0..EVENTS {
            let mut debug = program.debug_session(GraphEvent::Tick, &state).unwrap();
            while debug.step().unwrap().is_some() {}
            let (next, signals) = debug.finish().unwrap();
            state = next;
            black_box(signals);
        }
        eprintln!(
            "{EVENTS} synthetic events, normal {normal:?}, stepped {:?}",
            start.elapsed()
        );
        black_box(state);
    }
}
