use std::collections::{BTreeMap, HashSet};

pub const MAX_GRAPH_NODES: usize = 256;
pub const GRAPH_VARIABLES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Number(f32),
    Bool(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    Number,
    Bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeKind {
    Start,
    Tick,
    Number(f32),
    Bool(bool),
    GetNumber(u16),
    Add,
    Greater,
    SetNumber(u16),
    Branch,
    Emit(u32),
}

impl NodeKind {
    pub fn output(self) -> Option<ValueType> {
        match self {
            Self::Number(_) | Self::GetNumber(_) | Self::Add => Some(ValueType::Number),
            Self::Bool(_) | Self::Greater => Some(ValueType::Bool),
            _ => None,
        }
    }
    pub fn inputs(self) -> &'static [ValueType] {
        use ValueType::*;
        match self {
            Self::Add | Self::Greater => &[Number, Number],
            Self::SetNumber(_) => &[Number],
            Self::Branch => &[Bool],
            _ => &[],
        }
    }
    pub fn accepts_exec(self) -> bool {
        matches!(self, Self::SetNumber(_) | Self::Branch | Self::Emit(_))
    }
    pub fn has_port(self, port: ExecPort) -> bool {
        match self {
            Self::Start | Self::Tick | Self::SetNumber(_) | Self::Emit(_) => port == ExecPort::Next,
            Self::Branch => matches!(port, ExecPort::True | ExecPort::False),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphNode {
    pub id: u32,
    pub kind: NodeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExecPort {
    Next,
    True,
    False,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecLink {
    pub from: u32,
    pub port: ExecPort,
    pub to: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataLink {
    pub from: u32,
    pub to: u32,
    pub input: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub exec: Vec<ExecLink>,
    pub data: Vec<DataLink>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphEvent {
    Start,
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphState {
    numbers: [f32; GRAPH_VARIABLES],
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            numbers: [0.; GRAPH_VARIABLES],
        }
    }
}

impl GraphState {
    pub fn number(&self, slot: u16) -> Option<f32> {
        self.numbers.get(slot as usize).copied()
    }
    pub fn set_number(&mut self, slot: u16, value: f32) -> Result<(), String> {
        if !value.is_finite() {
            return Err("Invalid graph number".into());
        }
        *self
            .numbers
            .get_mut(slot as usize)
            .ok_or("Invalid graph variable")? = value;
        Ok(())
    }
}

/// Validated, immutable graph with indexed connections.
pub struct Program {
    nodes: BTreeMap<u32, NodeKind>,
    exec: BTreeMap<(u32, ExecPort), u32>,
    data: BTreeMap<(u32, u8), u32>,
}

fn check_cycles(
    edges: &BTreeMap<u32, Vec<u32>>,
    nodes: &BTreeMap<u32, NodeKind>,
) -> Result<(), String> {
    fn visit(
        id: u32,
        edges: &BTreeMap<u32, Vec<u32>>,
        active: &mut HashSet<u32>,
        done: &mut HashSet<u32>,
    ) -> Result<(), String> {
        if done.contains(&id) {
            return Ok(());
        }
        if !active.insert(id) {
            return Err("Graph contains a cycle".into());
        }
        if let Some(next) = edges.get(&id) {
            for &n in next {
                visit(n, edges, active, done)?;
            }
        }
        active.remove(&id);
        done.insert(id);
        Ok(())
    }
    let (mut active, mut done) = (HashSet::new(), HashSet::new());
    for &id in nodes.keys() {
        visit(id, edges, &mut active, &mut done)?;
    }
    Ok(())
}

impl Graph {
    pub fn compile(&self) -> Result<Program, String> {
        if self.nodes.len() > MAX_GRAPH_NODES
            || self.exec.len() > MAX_GRAPH_NODES * 2
            || self.data.len() > MAX_GRAPH_NODES * 2
        {
            return Err("Graph exceeds node or connection limits".into());
        }
        let mut nodes = BTreeMap::new();
        for node in &self.nodes {
            if node.id == 0
                || nodes.insert(node.id, node.kind).is_some()
                || matches!(node.kind, NodeKind::Number(v) if !v.is_finite())
                || matches!(node.kind, NodeKind::GetNumber(s) | NodeKind::SetNumber(s) if s as usize >= GRAPH_VARIABLES)
            {
                return Err("Invalid graph node".into());
            }
        }
        let (mut exec, mut data) = (BTreeMap::new(), BTreeMap::new());
        let (mut exec_edges, mut data_edges) = (
            BTreeMap::<u32, Vec<u32>>::new(),
            BTreeMap::<u32, Vec<u32>>::new(),
        );
        for link in &self.exec {
            let from = *nodes.get(&link.from).ok_or("Missing execution source")?;
            let to = *nodes.get(&link.to).ok_or("Missing execution target")?;
            if !from.has_port(link.port)
                || !to.accepts_exec()
                || exec.insert((link.from, link.port), link.to).is_some()
            {
                return Err("Invalid or duplicate execution connection".into());
            }
            exec_edges.entry(link.from).or_default().push(link.to);
        }
        for link in &self.data {
            let from = nodes.get(&link.from).ok_or("Missing data source")?;
            let to = nodes.get(&link.to).ok_or("Missing data target")?;
            let expected = to
                .inputs()
                .get(link.input as usize)
                .ok_or("Invalid data input")?;
            if from.output() != Some(*expected)
                || data.insert((link.to, link.input), link.from).is_some()
            {
                return Err("Incompatible or duplicate data connection".into());
            }
            data_edges.entry(link.to).or_default().push(link.from);
        }
        for (&id, kind) in &nodes {
            for input in 0..kind.inputs().len() {
                if !data.contains_key(&(id, input as u8)) {
                    return Err(format!("Node {id} is missing input {input}"));
                }
            }
        }
        check_cycles(&exec_edges, &nodes)?;
        check_cycles(&data_edges, &nodes)?;
        Ok(Program { nodes, exec, data })
    }
}

impl Program {
    fn evaluate(
        &self,
        id: u32,
        state: &GraphState,
        cache: &mut BTreeMap<u32, Value>,
    ) -> Result<Value, String> {
        if let Some(&value) = cache.get(&id) {
            return Ok(value);
        }
        let input = |n, cache: &mut BTreeMap<u32, Value>| -> Result<f32, String> {
            let source = self.data.get(&(id, n)).ok_or("Missing numeric input")?;
            match self.evaluate(*source, state, cache)? {
                Value::Number(v) => Ok(v),
                _ => Err("Expected number".into()),
            }
        };
        let value = match self.nodes.get(&id).ok_or("Missing node")? {
            NodeKind::Number(v) => Value::Number(*v),
            NodeKind::Bool(v) => Value::Bool(*v),
            NodeKind::GetNumber(slot) => {
                Value::Number(state.number(*slot).ok_or("Invalid variable")?)
            }
            NodeKind::Add => Value::Number(input(0, cache)? + input(1, cache)?),
            NodeKind::Greater => Value::Bool(input(0, cache)? > input(1, cache)?),
            _ => return Err("Node has no data output".into()),
        };
        if matches!(value, Value::Number(v) if !v.is_finite()) {
            return Err("Graph number overflow".into());
        }
        cache.insert(id, value);
        Ok(value)
    }

    /// Run all matching event nodes in ID order. State changes commit only on success.
    pub fn run(&self, event: GraphEvent, state: &mut GraphState) -> Result<Vec<u32>, String> {
        self.run_internal(event, state, None)
    }

    /// Return the execution node IDs in the order they ran.
    pub fn run_traced(
        &self,
        event: GraphEvent,
        state: &mut GraphState,
    ) -> Result<(Vec<u32>, Vec<u32>), String> {
        let mut trace = Vec::new();
        let signals = self.run_internal(event, state, Some(&mut trace))?;
        Ok((signals, trace))
    }

    fn run_internal(
        &self,
        event: GraphEvent,
        state: &mut GraphState,
        mut trace: Option<&mut Vec<u32>>,
    ) -> Result<Vec<u32>, String> {
        let mut next_state = state.clone();
        let mut signals = Vec::new();
        let mut budget = 1024usize;
        for (&root, &kind) in &self.nodes {
            if !matches!(
                (event, kind),
                (GraphEvent::Start, NodeKind::Start) | (GraphEvent::Tick, NodeKind::Tick)
            ) {
                continue;
            }
            let mut current = Some(root);
            while let Some(id) = current {
                if budget == 0 {
                    return Err("Graph execution budget exceeded".into());
                }
                budget -= 1;
                if let Some(trace) = trace.as_mut() {
                    trace.push(id);
                }
                let mut port = ExecPort::Next;
                let mut cache = BTreeMap::new();
                match self.nodes[&id] {
                    NodeKind::SetNumber(slot) => {
                        let source = self.data[&(id, 0)];
                        let Value::Number(value) =
                            self.evaluate(source, &next_state, &mut cache)?
                        else {
                            return Err("Expected number".into());
                        };
                        next_state.set_number(slot, value)?;
                    }
                    NodeKind::Branch => {
                        let source = self.data[&(id, 0)];
                        let Value::Bool(value) = self.evaluate(source, &next_state, &mut cache)?
                        else {
                            return Err("Expected boolean".into());
                        };
                        port = if value {
                            ExecPort::True
                        } else {
                            ExecPort::False
                        };
                    }
                    NodeKind::Emit(signal) => signals.push(signal),
                    _ => {}
                }
                current = self.exec.get(&(id, port)).copied();
            }
        }
        *state = next_state;
        Ok(signals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter() -> Graph {
        use NodeKind::*;
        Graph {
            nodes: [
                (1, Tick),
                (2, GetNumber(0)),
                (3, Number(1.)),
                (4, Add),
                (5, SetNumber(0)),
                (6, Number(2.)),
                (7, Greater),
                (8, Branch),
                (9, Emit(42)),
            ]
            .into_iter()
            .map(|(id, kind)| GraphNode { id, kind })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 5,
                },
                ExecLink {
                    from: 5,
                    port: ExecPort::Next,
                    to: 8,
                },
                ExecLink {
                    from: 8,
                    port: ExecPort::True,
                    to: 9,
                },
            ],
            data: vec![
                DataLink {
                    from: 2,
                    to: 4,
                    input: 0,
                },
                DataLink {
                    from: 3,
                    to: 4,
                    input: 1,
                },
                DataLink {
                    from: 4,
                    to: 5,
                    input: 0,
                },
                DataLink {
                    from: 2,
                    to: 7,
                    input: 0,
                },
                DataLink {
                    from: 6,
                    to: 7,
                    input: 1,
                },
                DataLink {
                    from: 7,
                    to: 8,
                    input: 0,
                },
            ],
        }
    }

    #[test]
    fn graph_executes_typed_values_and_reads_updated_variables() {
        let program = counter().compile().unwrap();
        let mut state = GraphState::default();
        assert!(program
            .run(GraphEvent::Start, &mut state)
            .unwrap()
            .is_empty());
        assert!(program
            .run(GraphEvent::Tick, &mut state)
            .unwrap()
            .is_empty());
        assert!(program
            .run(GraphEvent::Tick, &mut state)
            .unwrap()
            .is_empty());
        assert_eq!(program.run(GraphEvent::Tick, &mut state).unwrap(), vec![42]);
        assert_eq!(state.number(0), Some(3.));
    }

    #[test]
    fn graph_rejects_wrong_types_cycles_and_missing_inputs() {
        let mut graph = counter();
        graph.data[0].from = 7;
        assert!(graph.compile().is_err());
        let mut graph = counter();
        graph.data[0].from = 4;
        assert!(graph.compile().is_err());
        let mut graph = counter();
        graph.exec.push(ExecLink {
            from: 9,
            port: ExecPort::Next,
            to: 5,
        });
        assert!(graph.compile().is_err());
        let mut graph = counter();
        graph.data.pop();
        assert!(graph.compile().is_err());
    }

    #[test]
    fn graph_overflow_does_not_commit_partial_state() {
        use NodeKind::*;
        let graph = Graph {
            nodes: [
                (1, Start),
                (2, Number(1.)),
                (3, SetNumber(0)),
                (4, Number(f32::MAX)),
                (5, Add),
                (6, SetNumber(1)),
            ]
            .into_iter()
            .map(|(id, kind)| GraphNode { id, kind })
            .collect(),
            exec: vec![
                ExecLink {
                    from: 1,
                    port: ExecPort::Next,
                    to: 3,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 6,
                },
            ],
            data: vec![
                DataLink {
                    from: 2,
                    to: 3,
                    input: 0,
                },
                DataLink {
                    from: 4,
                    to: 5,
                    input: 0,
                },
                DataLink {
                    from: 4,
                    to: 5,
                    input: 1,
                },
                DataLink {
                    from: 5,
                    to: 6,
                    input: 0,
                },
            ],
        };
        let mut state = GraphState::default();
        assert!(graph
            .compile()
            .unwrap()
            .run(GraphEvent::Start, &mut state)
            .is_err());
        assert_eq!(state, GraphState::default());
    }
}
