use gana_runtime::{
    DataLink, ExecLink, ExecPort, Graph, GraphNode, GraphState, NodeKind, MAX_GRAPH_NODES,
};
use std::collections::BTreeMap;

pub const WIDTH: f32 = 158.;
pub const HEIGHT: f32 = 108.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    ExecIn,
    ExecOut(ExecPort),
    DataIn(u8),
    DataOut,
}

pub fn ports(kind: NodeKind) -> Vec<(Port, [f32; 2])> {
    let mut ports = Vec::new();
    if kind.accepts_exec() {
        ports.push((Port::ExecIn, [0., 34.]));
    }
    for (port, y) in [
        (ExecPort::Next, 34.),
        (ExecPort::True, 34.),
        (ExecPort::False, 52.),
    ] {
        if kind.has_port(port) {
            ports.push((Port::ExecOut(port), [WIDTH, y]));
        }
    }
    for i in 0..kind.inputs().len() {
        ports.push((Port::DataIn(i as u8), [0., 70. + i as f32 * 20.]));
    }
    if kind.output().is_some() {
        ports.push((Port::DataOut, [WIDTH, 70.]));
    }
    ports
}

pub fn title(kind: NodeKind) -> String {
    match kind {
        NodeKind::Start => "Start".into(),
        NodeKind::Tick => "Tick".into(),
        NodeKind::Number(v) => format!("Number {v}"),
        NodeKind::Bool(v) => format!("Boolean {v}"),
        NodeKind::GetNumber(v) => format!("Get variable {v}"),
        NodeKind::SetNumber(v) => format!("Set variable {v}"),
        NodeKind::Add => "Add".into(),
        NodeKind::Greater => "Greater than".into(),
        NodeKind::Branch => "Branch".into(),
        NodeKind::Emit(v) => format!("Signal {v}"),
    }
}

pub struct GraphEditor {
    pub active: bool,
    pub dirty: bool,
    pub state: GraphState,
    pub trace: Vec<u32>,
    pub graph: Graph,
    pub positions: BTreeMap<u32, [f32; 2]>,
    pub selected: Option<u32>,
    pub pending: Option<(u32, Port)>,
    pub pan: [f32; 2],
    drag: Option<(u32, [f32; 2], [f32; 2])>,
}

impl Default for GraphEditor {
    fn default() -> Self {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Start,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(1),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        Self {
            active: false,
            dirty: false,
            state: GraphState::default(),
            trace: Vec::new(),
            graph,
            positions: [(1, [32., 54.]), (2, [260., 54.])].into(),
            selected: None,
            pending: None,
            pan: [0.; 2],
            drag: None,
        }
    }
}

impl GraphEditor {
    pub fn encode(&self) -> Result<String, String> {
        let mut text = self.graph.encode()?;
        for (&id, &[x, y]) in &self.positions {
            if ![x, y].iter().all(|v| v.is_finite() && v.abs() <= 10000.) {
                return Err("Invalid graph position".into());
            }
            text.push_str(&format!("position {id} {x} {y}\n"));
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > 64 * 1024 {
            return Err("Graph file is too large".into());
        }
        let mut positions = BTreeMap::new();
        let mut graph_text = String::new();
        for line in text.lines() {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.first() == Some(&"position") {
                let ["position", id, x, y] = parts.as_slice() else {
                    return Err("Invalid graph position".into());
                };
                let id = id.parse::<u32>().map_err(|_| "Invalid graph position")?;
                let pos = [
                    x.parse::<f32>().map_err(|_| "Invalid graph position")?,
                    y.parse::<f32>().map_err(|_| "Invalid graph position")?,
                ];
                if !pos.iter().all(|v| v.is_finite() && v.abs() <= 10000.)
                    || positions.insert(id, pos).is_some()
                {
                    return Err("Invalid graph position".into());
                }
            } else {
                graph_text.push_str(line);
                graph_text.push('\n');
            }
        }
        let graph = Graph::decode(&graph_text)?;
        if positions
            .keys()
            .any(|id| !graph.nodes.iter().any(|n| n.id == *id))
        {
            return Err("Position references a missing node".into());
        }
        for (i, node) in graph.nodes.iter().enumerate() {
            positions
                .entry(node.id)
                .or_insert([32. + (i % 3) as f32 * 210., 54. + (i / 3) as f32 * 140.]);
        }
        Ok(Self {
            active: true,
            dirty: false,
            state: GraphState::default(),
            trace: Vec::new(),
            graph,
            positions,
            selected: None,
            pending: None,
            pan: [0.; 2],
            drag: None,
        })
    }

    pub fn add(&mut self, kind: NodeKind) -> Result<u32, String> {
        if self.graph.nodes.len() >= MAX_GRAPH_NODES {
            return Err("Graph node limit reached".into());
        }
        let id = (1..=u32::MAX)
            .find(|id| !self.positions.contains_key(id))
            .ok_or("No node IDs")?;
        let n = self.graph.nodes.len();
        let position = [32. + (n % 3) as f32 * 210., 54. + (n / 3) as f32 * 140.];
        self.graph.nodes.push(GraphNode { id, kind });
        self.dirty = true;
        self.trace.clear();
        self.positions.insert(id, position);
        self.selected = Some(id);
        self.active = true;
        self.pan = [0.; 2];
        Ok(id)
    }

    pub fn delete_selected(&mut self) {
        let Some(id) = self.selected.take() else {
            return;
        };
        self.graph.nodes.retain(|n| n.id != id);
        self.graph.exec.retain(|l| l.from != id && l.to != id);
        self.graph.data.retain(|l| l.from != id && l.to != id);
        self.positions.remove(&id);
        self.dirty = true;
        self.trace.clear();
        self.pending = None;
    }

    pub fn adjust_selected(&mut self, delta: i32) {
        let Some(node) = self
            .graph
            .nodes
            .iter_mut()
            .find(|n| Some(n.id) == self.selected)
        else {
            return;
        };
        node.kind = match node.kind {
            NodeKind::Number(v) => NodeKind::Number((v + delta as f32).clamp(-1e6, 1e6)),
            NodeKind::Bool(v) => NodeKind::Bool(!v),
            NodeKind::GetNumber(v) => NodeKind::GetNumber((v as i32 + delta).clamp(0, 63) as u16),
            NodeKind::SetNumber(v) => NodeKind::SetNumber((v as i32 + delta).clamp(0, 63) as u16),
            NodeKind::Emit(v) => {
                NodeKind::Emit((v as i64 + delta as i64).clamp(0, u32::MAX as i64) as u32)
            }
            other => other,
        };
        self.dirty = true;
        self.trace.clear();
    }

    pub fn click(&mut self, point: [f32; 2]) -> String {
        let p = [point[0] + self.pan[0], point[1] + self.pan[1]];
        for node in self.graph.nodes.iter().rev() {
            let Some(&pos) = self.positions.get(&node.id) else {
                continue;
            };
            let local = [p[0] - pos[0], p[1] - pos[1]];
            for (port, at) in ports(node.kind) {
                if (local[0] - at[0]).hypot(local[1] - at[1]) <= 10. {
                    let id = node.id;
                    self.selected = Some(id);
                    return self.connect_port(id, port);
                }
            }
            if (0. ..=WIDTH).contains(&local[0]) && (0. ..=HEIGHT).contains(&local[1]) {
                self.selected = Some(node.id);
                if local[1] <= 24. {
                    self.drag = Some((node.id, p, pos));
                }
                return title(node.kind);
            }
        }
        self.selected = None;
        self.pending = None;
        "Graph canvas".into()
    }

    fn connect_port(&mut self, id: u32, port: Port) -> String {
        match port {
            Port::ExecOut(_) | Port::DataOut => {
                self.pending = Some((id, port));
                "Choose an input port".into()
            }
            Port::ExecIn | Port::DataIn(_) => {
                let Some((from, source)) = self.pending.take() else {
                    return "Choose an output port first".into();
                };
                let kind = |id| self.graph.nodes.iter().find(|n| n.id == id).map(|n| n.kind);
                let (Some(a), Some(b)) = (kind(from), kind(id)) else {
                    return "Missing node".into();
                };
                match (source, port) {
                    (Port::ExecOut(port), Port::ExecIn) if from != id && b.accepts_exec() => {
                        self.graph.exec.retain(|l| l.from != from || l.port != port);
                        self.graph.exec.push(ExecLink { from, port, to: id });
                    }
                    (Port::DataOut, Port::DataIn(input))
                        if from != id
                            && a.output().is_some()
                            && a.output() == b.inputs().get(input as usize).copied() =>
                    {
                        self.graph.data.retain(|l| l.to != id || l.input != input);
                        self.graph.data.push(DataLink {
                            from,
                            to: id,
                            input,
                        });
                    }
                    _ => return "Incompatible ports".into(),
                }
                self.dirty = true;
                self.trace.clear();
                "Ports connected".into()
            }
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn run_preview(&mut self, event: gana_runtime::GraphEvent) -> Result<Vec<u32>, String> {
        self.trace.clear();
        let program = self.graph.compile()?;
        let (signals, trace) = program.run_traced(event, &mut self.state)?;
        self.trace = trace;
        Ok(signals)
    }

    pub fn reset_preview(&mut self) {
        self.state = GraphState::default();
        self.trace.clear();
    }
    pub fn move_pointer(&mut self, point: [f32; 2]) {
        if let Some((id, start, pos)) = self.drag {
            let p = [point[0] + self.pan[0], point[1] + self.pan[1]];
            let next = [
                (pos[0] + p[0] - start[0]).clamp(-10000., 10000.),
                (pos[1] + p[1] - start[1]).clamp(-10000., 10000.),
            ];
            if self.positions.get(&id) != Some(&next) {
                self.positions.insert(id, next);
                self.dirty = true;
            }
        }
    }
    pub fn end_drag(&mut self) {
        self.drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_highlights_executed_nodes_and_resets_after_edits() {
        let mut editor = GraphEditor::default();
        assert_eq!(
            editor.run_preview(gana_runtime::GraphEvent::Start).unwrap(),
            vec![1]
        );
        assert_eq!(editor.trace, vec![1, 2]);
        editor.add(NodeKind::Tick).unwrap();
        assert!(editor.trace.is_empty());
        editor.run_preview(gana_runtime::GraphEvent::Tick).unwrap();
        assert_eq!(editor.trace.len(), 1);
        editor.reset_preview();
        assert!(editor.trace.is_empty());
        assert_eq!(editor.state, GraphState::default());
    }

    #[test]
    fn graph_canvas_connects_typed_ports_and_round_trips_layout() {
        let mut editor = GraphEditor::default();
        let number = editor.add(NodeKind::Number(1.)).unwrap();
        let set = editor.add(NodeKind::SetNumber(0)).unwrap();
        assert_eq!(
            editor.connect_port(number, Port::DataOut),
            "Choose an input port"
        );
        assert_eq!(editor.connect_port(set, Port::DataIn(0)), "Ports connected");
        editor.connect_port(1, Port::ExecOut(ExecPort::Next));
        assert_eq!(
            editor.connect_port(set, Port::DataIn(0)),
            "Incompatible ports"
        );
        editor.connect_port(1, Port::ExecOut(ExecPort::Next));
        assert_eq!(editor.connect_port(set, Port::ExecIn), "Ports connected");
        let restored = GraphEditor::decode(&editor.encode().unwrap()).unwrap();
        assert_eq!(restored.positions, editor.positions);
        assert!(restored.graph.compile().is_ok());
        editor.selected = Some(number);
        editor.delete_selected();
        assert!(editor.graph.data.is_empty());
        assert!(editor.graph.compile().is_err());
    }

    #[test]
    fn dragging_and_invalid_layout_are_handled() {
        let mut editor = GraphEditor::default();
        editor.click([40., 60.]);
        assert!(editor.dragging());
        editor.move_pointer([60., 80.]);
        editor.end_drag();
        assert_eq!(editor.positions[&1], [52., 74.]);
        assert!(GraphEditor::decode("gana-graph 1\nposition 99 NaN 0\n").is_err());
    }
}
