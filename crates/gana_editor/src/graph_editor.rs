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
        NodeKind::Interact => "On interact".into(),
        NodeKind::InteractObject(v) => format!("On interact with {v}"),
        NodeKind::UiClick(v) => format!("On UI click {v}"),
        NodeKind::CinematicMarker => "On cinematic marker".into(),
        NodeKind::NamedCinematicMarker(id) => format!("On cue {id}"),
        NodeKind::TickCount => "Tick count".into(),
        NodeKind::EveryTicks(v) => format!("Every {v} ticks"),
        NodeKind::AfterTicks(v) => format!("After {v} ticks"),
        NodeKind::Number(v) => format!("Number {v}"),
        NodeKind::Bool(v) => format!("Boolean {v}"),
        NodeKind::GetNumber(v) => format!("Get variable {v}"),
        NodeKind::SetNumber(v) => format!("Set variable {v}"),
        NodeKind::Add => "Add".into(),
        NodeKind::Subtract => "Subtract".into(),
        NodeKind::Multiply => "Multiply".into(),
        NodeKind::Divide => "Divide".into(),
        NodeKind::Greater => "Greater than".into(),
        NodeKind::Not => "Not".into(),
        NodeKind::And => "And".into(),
        NodeKind::Or => "Or".into(),
        NodeKind::Branch => "Branch".into(),
        NodeKind::Emit(v) => format!("Signal {v}"),
        NodeKind::SetVisible(v) => format!("Set visible {v}"),
        NodeKind::SetSunIntensity => "Set sun intensity".into(),
        NodeKind::SetUiVisible(v) => format!("Set UI visible {v}"),
        NodeKind::SetLocale(v) => format!("Set locale {v}"),
        NodeKind::PlaySceneCinematic => "Play scene cinematic".into(),
    }
}

#[derive(Clone)]
struct Snapshot {
    graph: Graph,
    positions: BTreeMap<u32, [f32; 2]>,
    selected: Option<u32>,
}

pub struct ValueEdit {
    pub text: String,
    replace: bool,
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
    pub value_edit: Option<ValueEdit>,
    drag: Option<(u32, [f32; 2], [f32; 2])>,
    drag_recorded: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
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
            value_edit: None,
            drag: None,
            drag_recorded: false,
            undo: Vec::new(),
            redo: Vec::new(),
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
            value_edit: None,
            drag: None,
            drag_recorded: false,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            graph: self.graph.clone(),
            positions: self.positions.clone(),
            selected: self.selected,
        }
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > 32 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.graph = snapshot.graph;
        self.positions = snapshot.positions;
        self.selected = snapshot.selected;
        self.pending = None;
        self.drag = None;
        self.dirty = true;
        self.reset_preview();
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn disconnect_selected(&mut self) -> bool {
        let Some(id) = self.selected else {
            return false;
        };
        if !self.graph.exec.iter().any(|l| l.from == id || l.to == id)
            && !self.graph.data.iter().any(|l| l.from == id || l.to == id)
        {
            return false;
        }
        self.checkpoint();
        self.graph.exec.retain(|l| l.from != id && l.to != id);
        self.graph.data.retain(|l| l.from != id && l.to != id);
        self.dirty = true;
        self.reset_preview();
        true
    }

    pub fn begin_value_edit(&mut self) -> Result<(), String> {
        let kind = self
            .graph
            .nodes
            .iter()
            .find(|n| Some(n.id) == self.selected)
            .map(|n| n.kind)
            .ok_or("Select a graph node first")?;
        let text = match kind {
            NodeKind::Number(v) => v.to_string(),
            NodeKind::Bool(v) => v.to_string(),
            NodeKind::GetNumber(v) | NodeKind::SetNumber(v) => v.to_string(),
            NodeKind::Emit(v) => v.to_string(),
            NodeKind::SetVisible(v)
            | NodeKind::SetUiVisible(v)
            | NodeKind::InteractObject(v)
            | NodeKind::UiClick(v)
            | NodeKind::SetLocale(v)
            | NodeKind::NamedCinematicMarker(v) => v.to_string(),
            NodeKind::EveryTicks(v) | NodeKind::AfterTicks(v) => v.to_string(),
            _ => return Err("This node has no editable value".into()),
        };
        self.value_edit = Some(ValueEdit {
            text,
            replace: true,
        });
        Ok(())
    }

    pub fn value_char(&mut self, ch: char) {
        let Some(edit) = &mut self.value_edit else {
            return;
        };
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '+') {
            if edit.replace {
                edit.text.clear();
                edit.replace = false;
            }
            if edit.text.len() < 32 {
                edit.text.push(ch);
            }
        }
    }

    pub fn value_backspace(&mut self) {
        if let Some(edit) = &mut self.value_edit {
            if edit.replace {
                edit.text.clear();
                edit.replace = false;
            } else {
                edit.text.pop();
            }
        }
    }

    pub fn commit_value(&mut self) -> Result<(), String> {
        let edit = self
            .value_edit
            .as_ref()
            .ok_or("No graph value is being edited")?;
        let index = self
            .graph
            .nodes
            .iter()
            .position(|n| Some(n.id) == self.selected)
            .ok_or("Select a graph node first")?;
        let text = edit.text.as_str();
        let next = match self.graph.nodes[index].kind {
            NodeKind::Number(_) => NodeKind::Number(
                text.parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or("Enter a finite number")?,
            ),
            NodeKind::Bool(_) => NodeKind::Bool(text.parse().map_err(|_| "Enter true or false")?),
            NodeKind::GetNumber(_) | NodeKind::SetNumber(_) => {
                let slot = text
                    .parse::<u16>()
                    .ok()
                    .filter(|v| (*v as usize) < gana_runtime::GRAPH_VARIABLES)
                    .ok_or("Enter a variable from 0 to 63")?;
                if matches!(self.graph.nodes[index].kind, NodeKind::GetNumber(_)) {
                    NodeKind::GetNumber(slot)
                } else {
                    NodeKind::SetNumber(slot)
                }
            }
            NodeKind::InteractObject(_) => NodeKind::InteractObject(
                text.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive object ID")?,
            ),
            NodeKind::NamedCinematicMarker(_) => NodeKind::NamedCinematicMarker(
                text.parse().map_err(|_| "Enter a cinematic marker ID")?,
            ),
            NodeKind::SetLocale(_) => NodeKind::SetLocale(
                text.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive locale ID")?,
            ),
            NodeKind::UiClick(_) => NodeKind::UiClick(
                text.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive UI button ID")?,
            ),
            NodeKind::SetUiVisible(_) => NodeKind::SetUiVisible(
                text.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive UI node ID")?,
            ),
            NodeKind::SetVisible(_) => NodeKind::SetVisible(
                text.parse::<u64>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive object ID")?,
            ),
            NodeKind::Emit(_) => {
                NodeKind::Emit(text.parse().map_err(|_| "Enter a nonnegative signal ID")?)
            }
            NodeKind::EveryTicks(_) | NodeKind::AfterTicks(_) => {
                let ticks = text
                    .parse::<u32>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or("Enter a positive tick count")?;
                if matches!(self.graph.nodes[index].kind, NodeKind::EveryTicks(_)) {
                    NodeKind::EveryTicks(ticks)
                } else {
                    NodeKind::AfterTicks(ticks)
                }
            }
            _ => return Err("This node has no editable value".into()),
        };
        if self.graph.nodes[index].kind != next {
            self.checkpoint();
            self.graph.nodes[index].kind = next;
            self.dirty = true;
            self.reset_preview();
        }
        self.value_edit = None;
        Ok(())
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
        self.checkpoint();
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
        let Some(id) = self.selected else {
            return;
        };
        self.checkpoint();
        self.selected = None;
        self.graph.nodes.retain(|n| n.id != id);
        self.graph.exec.retain(|l| l.from != id && l.to != id);
        self.graph.data.retain(|l| l.from != id && l.to != id);
        self.positions.remove(&id);
        self.dirty = true;
        self.trace.clear();
        self.pending = None;
    }

    pub fn adjust_selected(&mut self, delta: i32) {
        let Some(index) = self
            .graph
            .nodes
            .iter()
            .position(|n| Some(n.id) == self.selected)
        else {
            return;
        };
        let kind = self.graph.nodes[index].kind;
        let next = match kind {
            NodeKind::Number(v) => NodeKind::Number((v + delta as f32).clamp(-1e6, 1e6)),
            NodeKind::Bool(v) => NodeKind::Bool(!v),
            NodeKind::GetNumber(v) => NodeKind::GetNumber((v as i32 + delta).clamp(0, 63) as u16),
            NodeKind::SetNumber(v) => NodeKind::SetNumber((v as i32 + delta).clamp(0, 63) as u16),
            NodeKind::SetVisible(v) => {
                NodeKind::SetVisible(v.saturating_add_signed(i64::from(delta)).max(1))
            }
            NodeKind::SetUiVisible(v) => {
                NodeKind::SetUiVisible(v.saturating_add_signed(i64::from(delta)).max(1))
            }
            NodeKind::Emit(v) => {
                NodeKind::Emit((v as i64 + delta as i64).clamp(0, u32::MAX as i64) as u32)
            }
            NodeKind::EveryTicks(v) => NodeKind::EveryTicks(v.saturating_add_signed(delta).max(1)),
            NodeKind::AfterTicks(v) => NodeKind::AfterTicks(v.saturating_add_signed(delta).max(1)),
            other => other,
        };
        if next == kind {
            return;
        }
        self.checkpoint();
        self.graph.nodes[index].kind = next;
        self.dirty = true;
        self.trace.clear();
    }

    pub fn click(&mut self, point: [f32; 2]) -> String {
        if self.value_edit.is_some() {
            return "Finish editing the value first".into();
        }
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
                    self.drag_recorded = false;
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
                        self.checkpoint();
                        self.graph.exec.retain(|l| l.from != from || l.port != port);
                        self.graph.exec.push(ExecLink { from, port, to: id });
                    }
                    (Port::DataOut, Port::DataIn(input))
                        if from != id
                            && a.output().is_some()
                            && a.output() == b.inputs().get(input as usize).copied() =>
                    {
                        self.checkpoint();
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
                if !self.drag_recorded {
                    self.checkpoint();
                    self.drag_recorded = true;
                }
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
    fn graph_value_entry_validates_and_undoes_changes() {
        let mut editor = GraphEditor::default();
        let id = editor.add(NodeKind::Number(1.)).unwrap();
        editor.begin_value_edit().unwrap();
        for ch in "-12.5".chars() {
            editor.value_char(ch);
        }
        editor.commit_value().unwrap();
        assert_eq!(
            editor.graph.nodes.iter().find(|n| n.id == id).unwrap().kind,
            NodeKind::Number(-12.5)
        );
        assert!(editor.undo());
        editor.selected = Some(id);
        editor.begin_value_edit().unwrap();
        editor.value_char('x');
        assert!(editor.commit_value().is_err());
        assert!(editor.value_edit.is_some());
        editor.value_edit = None;
        let slot = editor.add(NodeKind::GetNumber(0)).unwrap();
        editor.begin_value_edit().unwrap();
        for ch in "64".chars() {
            editor.value_char(ch);
        }
        assert!(editor.commit_value().is_err());
        editor.value_backspace();
        editor.commit_value().unwrap();
        assert_eq!(
            editor
                .graph
                .nodes
                .iter()
                .find(|n| n.id == slot)
                .unwrap()
                .kind,
            NodeKind::GetNumber(6)
        );
    }

    #[test]
    fn graph_history_restores_connections_and_groups_drag_moves() {
        let mut editor = GraphEditor {
            selected: Some(2),
            ..Default::default()
        };
        assert!(editor.disconnect_selected());
        assert!(editor.graph.exec.is_empty());
        assert!(editor.undo());
        assert_eq!(editor.graph.exec.len(), 1);
        assert!(editor.redo());
        assert!(editor.graph.exec.is_empty());
        editor.click([40., 60.]);
        editor.move_pointer([50., 70.]);
        editor.move_pointer([60., 80.]);
        editor.end_drag();
        assert!(editor.undo());
        assert_eq!(editor.positions[&1], [32., 54.]);
        assert!(editor.redo());
        assert_eq!(editor.positions[&1], [52., 74.]);
        editor.add(NodeKind::Tick).unwrap();
        assert!(!editor.redo());
    }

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
