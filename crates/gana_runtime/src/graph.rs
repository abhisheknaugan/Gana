use std::collections::{BTreeMap, HashSet};

#[path = "graph_debug.rs"]
mod debug;
pub use debug::{
    GraphDebugChange, GraphDebugProbe, GraphDebugSession, GraphDebugStep, GraphDebugStop,
    GraphDebugValue,
};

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
    Interact,
    InteractObject(u64),
    UiClick(u64),
    CinematicMarker,
    NamedCinematicMarker(u64),
    TickCount,
    EveryTicks(u32),
    AfterTicks(u32),
    Number(f32),
    Bool(bool),
    GetNumber(u16),
    Add,
    Subtract,
    Multiply,
    Divide,
    Greater,
    Not,
    And,
    Or,
    SetNumber(u16),
    SetVisible(u64),
    SetSunIntensity,
    SetUiVisible(u64),
    SetLocale(u64),
    PlaySceneCinematic,
    Branch,
    Emit(u32),
}

impl NodeKind {
    pub fn output(self) -> Option<ValueType> {
        match self {
            Self::Number(_)
            | Self::TickCount
            | Self::GetNumber(_)
            | Self::Add
            | Self::Subtract
            | Self::Multiply
            | Self::Divide => Some(ValueType::Number),
            Self::Bool(_) | Self::Greater | Self::Not | Self::And | Self::Or => {
                Some(ValueType::Bool)
            }
            _ => None,
        }
    }
    pub fn inputs(self) -> &'static [ValueType] {
        use ValueType::*;
        match self {
            Self::Add | Self::Subtract | Self::Multiply | Self::Divide | Self::Greater => {
                &[Number, Number]
            }
            Self::Not => &[Bool],
            Self::And | Self::Or => &[Bool, Bool],
            Self::SetNumber(_) | Self::SetSunIntensity => &[Number],
            Self::Branch | Self::SetVisible(_) | Self::SetUiVisible(_) => &[Bool],
            _ => &[],
        }
    }
    pub fn accepts_exec(self) -> bool {
        matches!(
            self,
            Self::SetNumber(_)
                | Self::SetVisible(_)
                | Self::SetSunIntensity
                | Self::SetUiVisible(_)
                | Self::SetLocale(_)
                | Self::PlaySceneCinematic
                | Self::Branch
                | Self::Emit(_)
                | Self::EveryTicks(_)
                | Self::AfterTicks(_)
        )
    }
    pub fn has_port(self, port: ExecPort) -> bool {
        match self {
            Self::Start
            | Self::Tick
            | Self::Interact
            | Self::InteractObject(_)
            | Self::UiClick(_)
            | Self::CinematicMarker
            | Self::NamedCinematicMarker(_)
            | Self::SetNumber(_)
            | Self::SetVisible(_)
            | Self::SetSunIntensity
            | Self::SetUiVisible(_)
            | Self::SetLocale(_)
            | Self::PlaySceneCinematic
            | Self::Emit(_)
            | Self::EveryTicks(_)
            | Self::AfterTicks(_) => port == ExecPort::Next,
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

/// Static graph information for authoring and production checks. Reachability
/// follows execution links from event roots and the data inputs of reached nodes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GraphAnalysis {
    pub event_roots: Vec<u32>,
    pub reachable_nodes: Vec<u32>,
    pub unused_nodes: Vec<u32>,
    pub read_slots: Vec<u16>,
    pub written_slots: Vec<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphEvent {
    Start,
    Tick,
    Interact,
    InteractObject(u64),
    UiClick(u64),
    CinematicMarker(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphState {
    numbers: [f32; GRAPH_VARIABLES],
    ticks: u64,
    visibility: BTreeMap<u64, bool>,
    sun_intensity: Option<f32>,
    ui_visibility: BTreeMap<u64, bool>,
    cinematic_requested: bool,
    locale_requested: Option<u64>,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            numbers: [0.; GRAPH_VARIABLES],
            ticks: 0,
            visibility: BTreeMap::new(),
            sun_intensity: None,
            ui_visibility: BTreeMap::new(),
            cinematic_requested: false,
            locale_requested: None,
        }
    }
}

impl GraphState {
    pub(crate) fn encode_runtime_state(&self) -> Result<String, String> {
        use std::fmt::Write;
        if self.cinematic_requested
            || self.locale_requested.is_some()
            || self.numbers.iter().any(|v| !v.is_finite())
            || self
                .sun_intensity
                .is_some_and(|v| !(0.0..=8.0).contains(&v))
            || self.visibility.len() > MAX_GRAPH_NODES
            || self.ui_visibility.len() > MAX_GRAPH_NODES
        {
            return Err("Graph has pending requests or excessive state".into());
        }
        let mut out = format!("gana-graph-state 1\nticks {}\n", self.ticks);
        out.push_str("numbers");
        for number in self.numbers {
            write!(&mut out, " {:08x}", number.to_bits()).unwrap();
        }
        out.push('\n');
        if let Some(sun) = self.sun_intensity {
            writeln!(&mut out, "sun {:08x}", sun.to_bits()).unwrap();
        }
        for (label, values) in [("object", &self.visibility), ("ui", &self.ui_visibility)] {
            for (id, visible) in values {
                writeln!(&mut out, "{label} {id} {}", u8::from(*visible)).unwrap();
            }
        }
        Ok(out)
    }

    pub(crate) fn decode_runtime_state(text: &str, graph: &Graph) -> Result<Self, String> {
        if text.len() > 128 * 1024 {
            return Err("Graph state is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-graph-state 1") {
            return Err("Unsupported graph state".into());
        }
        let ticks = lines
            .next()
            .and_then(|s| s.strip_prefix("ticks "))
            .ok_or("Invalid graph ticks")?
            .parse()
            .map_err(|_| "Invalid graph ticks")?;
        let mut numbers = lines
            .next()
            .ok_or("Missing graph numbers")?
            .split_whitespace();
        if numbers.next() != Some("numbers") {
            return Err("Invalid graph numbers".into());
        }
        fn number(bits: &str) -> Result<f32, String> {
            if bits.len() != 8 || !bits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid graph number".into());
            }
            let value =
                f32::from_bits(u32::from_str_radix(bits, 16).map_err(|_| "Invalid graph number")?);
            if !value.is_finite() {
                return Err("Invalid graph number".into());
            }
            Ok(value)
        }
        let mut state = Self {
            ticks,
            ..Self::default()
        };
        for value in &mut state.numbers {
            *value = number(numbers.next().ok_or("Missing graph number")?)?;
        }
        if numbers.next().is_some() {
            return Err("Excess graph numbers".into());
        }
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            match fields.as_slice() {
                ["sun", bits]
                    if state.sun_intensity.is_none()
                        && graph
                            .nodes
                            .iter()
                            .any(|n| n.kind == NodeKind::SetSunIntensity) =>
                {
                    let value = number(bits)?;
                    if !(0.0..=8.0).contains(&value) {
                        return Err("Invalid sun intensity".into());
                    }
                    state.sun_intensity = Some(value);
                }
                [kind @ ("object" | "ui"), id, visible] => {
                    let id: u64 = id.parse().map_err(|_| "Invalid graph target")?;
                    let visible = match *visible {
                        "0" => false,
                        "1" => true,
                        _ => return Err("Invalid visibility".into()),
                    };
                    let (values, target) = if *kind == "object" {
                        (&mut state.visibility, NodeKind::SetVisible(id))
                    } else {
                        (&mut state.ui_visibility, NodeKind::SetUiVisible(id))
                    };
                    if id == 0
                        || !graph.nodes.iter().any(|n| n.kind == target)
                        || values.insert(id, visible).is_some()
                    {
                        return Err("Invalid or duplicate graph target".into());
                    }
                }
                _ => return Err("Invalid graph state entry".into()),
            }
        }
        Ok(state)
    }

    pub(crate) fn take_locale_request(&mut self) -> Option<u64> {
        self.locale_requested.take()
    }
    pub(crate) fn take_cinematic_request(&mut self) -> bool {
        std::mem::take(&mut self.cinematic_requested)
    }
    pub fn object_visible(&self, id: u64) -> bool {
        self.visibility.get(&id).copied().unwrap_or(true)
    }
    /// Explicit object visibility overrides for render invalidation.
    pub fn object_visibility(&self) -> &BTreeMap<u64, bool> {
        &self.visibility
    }
    pub fn sun_intensity(&self) -> Option<f32> {
        self.sun_intensity
    }
    pub(crate) fn ui_visibility(&self) -> &BTreeMap<u64, bool> {
        &self.ui_visibility
    }
    pub fn ticks(&self) -> u64 {
        self.ticks
    }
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
#[derive(Clone)]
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
            return Err(format!("Graph contains a cycle at node {id}"));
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
    /// Validate authored scene resources without constructing a play session.
    /// Runtime attachment still checks its live resource instances separately.
    pub fn validate_scene_references(&self, scene: &gana_core::Scene) -> Result<(), String> {
        self.validate_scene_objects(scene)?;
        let needs_ui = self
            .nodes
            .iter()
            .any(|node| matches!(node.kind, NodeKind::SetUiVisible(_) | NodeKind::UiClick(_)));
        let ui = if needs_ui {
            Some(
                crate::UiDocument::decode(
                    scene
                        .visual_ui
                        .as_deref()
                        .ok_or("Graph requires a UI document")?,
                )?
                .tree()?,
            )
        } else {
            None
        };
        let needs_locale = self
            .nodes
            .iter()
            .any(|node| matches!(node.kind, NodeKind::SetLocale(_)));
        let catalog = if needs_locale {
            Some(crate::LocalizationCatalog::decode(
                scene
                    .localization_catalog
                    .as_deref()
                    .ok_or("Graph requires a localization catalog")?,
            )?)
        } else {
            None
        };
        if self
            .nodes
            .iter()
            .any(|node| node.kind == NodeKind::PlaySceneCinematic)
        {
            crate::CinematicTimeline::decode(
                scene
                    .cinematic_timeline
                    .as_deref()
                    .ok_or("Graph requires a scene cinematic")?,
            )?;
        }
        for node in &self.nodes {
            match node.kind {
                NodeKind::SetUiVisible(id)
                    if !ui.as_ref().is_some_and(|tree| tree.has_node(id)) =>
                {
                    return Err(format!(
                        "Graph node {} references missing UI node {id}",
                        node.id
                    ))
                }
                NodeKind::UiClick(id) if !ui.as_ref().is_some_and(|tree| tree.has_button(id)) => {
                    return Err(format!(
                        "Graph node {} references missing UI button {id}",
                        node.id
                    ))
                }
                NodeKind::SetLocale(id) => {
                    catalog.as_ref().unwrap().locale_for_id(id)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Object IDs referenced by graph operations and interaction events.
    pub fn object_references(&self) -> std::collections::BTreeSet<u64> {
        self.nodes
            .iter()
            .filter_map(|node| match node.kind {
                NodeKind::SetVisible(id) | NodeKind::InteractObject(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// Check object references against the scene before attaching or exporting.
    pub fn validate_scene_objects(&self, scene: &gana_core::Scene) -> Result<(), String> {
        let objects: HashSet<_> = scene.objects.iter().map(|object| object.id).collect();
        self.validate_object_ids(&objects)
    }

    /// Check references against an authoritative object inventory.
    pub fn validate_object_ids(&self, objects: &HashSet<u64>) -> Result<(), String> {
        for node in &self.nodes {
            if let NodeKind::SetVisible(id) | NodeKind::InteractObject(id) = node.kind {
                if !objects.contains(&id) {
                    return Err(format!(
                        "Graph node {} references missing object {id}",
                        node.id
                    ));
                }
            }
        }
        Ok(())
    }

    /// Analyze a valid graph without executing it or changing runtime state.
    /// Slot lists describe reachable operations, not guaranteed execution paths.
    pub fn analyze(&self) -> Result<GraphAnalysis, String> {
        self.compile()?;
        let roots: Vec<_> = self
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.kind,
                    NodeKind::Start
                        | NodeKind::Tick
                        | NodeKind::Interact
                        | NodeKind::InteractObject(_)
                        | NodeKind::UiClick(_)
                        | NodeKind::CinematicMarker
                        | NodeKind::NamedCinematicMarker(_)
                )
            })
            .map(|node| node.id)
            .collect();
        let mut exec = BTreeMap::<u32, Vec<u32>>::new();
        let mut inputs = BTreeMap::<u32, Vec<u32>>::new();
        for link in &self.exec {
            exec.entry(link.from).or_default().push(link.to);
        }
        for link in &self.data {
            inputs.entry(link.to).or_default().push(link.from);
        }
        let mut reachable = std::collections::BTreeSet::new();
        let mut pending = roots.clone();
        while let Some(id) = pending.pop() {
            if reachable.insert(id) {
                if let Some(next) = exec.get(&id) {
                    pending.extend(next);
                }
                if let Some(next) = inputs.get(&id) {
                    pending.extend(next);
                }
            }
        }
        let mut reads = std::collections::BTreeSet::new();
        let mut writes = std::collections::BTreeSet::new();
        let mut unused = Vec::new();
        for node in &self.nodes {
            if !reachable.contains(&node.id) {
                unused.push(node.id);
                continue;
            }
            match node.kind {
                NodeKind::GetNumber(slot) => {
                    reads.insert(slot);
                }
                NodeKind::SetNumber(slot) => {
                    writes.insert(slot);
                }
                _ => {}
            }
        }
        let mut roots = roots;
        roots.sort_unstable();
        unused.sort_unstable();
        Ok(GraphAnalysis {
            event_roots: roots,
            reachable_nodes: reachable.into_iter().collect(),
            unused_nodes: unused,
            read_slots: reads.into_iter().collect(),
            written_slots: writes.into_iter().collect(),
        })
    }

    pub fn compile(&self) -> Result<Program, String> {
        if self.nodes.len() > MAX_GRAPH_NODES
            || self.exec.len() > MAX_GRAPH_NODES * 2
            || self.data.len() > MAX_GRAPH_NODES * 2
        {
            return Err("Graph exceeds node or connection limits".into());
        }
        let mut nodes = BTreeMap::new();
        for node in &self.nodes {
            if node.id == 0 {
                return Err("Graph node ID must be nonzero".into());
            }
            if nodes.insert(node.id, node.kind).is_some() {
                return Err(format!("Duplicate graph node {}", node.id));
            }
            if matches!(node.kind, NodeKind::Number(v) if !v.is_finite())
                || matches!(
                    node.kind,
                    NodeKind::EveryTicks(0)
                        | NodeKind::AfterTicks(0)
                        | NodeKind::SetVisible(0)
                        | NodeKind::SetUiVisible(0)
                        | NodeKind::SetLocale(0)
                        | NodeKind::InteractObject(0)
                        | NodeKind::UiClick(0)
                )
                || matches!(node.kind, NodeKind::GetNumber(s) | NodeKind::SetNumber(s) if s as usize >= GRAPH_VARIABLES)
            {
                return Err(format!("Invalid graph node {}: {:?}", node.id, node.kind));
            }
        }
        let (mut exec, mut data) = (BTreeMap::new(), BTreeMap::new());
        let (mut exec_edges, mut data_edges) = (
            BTreeMap::<u32, Vec<u32>>::new(),
            BTreeMap::<u32, Vec<u32>>::new(),
        );
        for link in &self.exec {
            let from = *nodes
                .get(&link.from)
                .ok_or_else(|| format!("Missing execution source {}", link.from))?;
            let to = *nodes
                .get(&link.to)
                .ok_or_else(|| format!("Missing execution target {}", link.to))?;
            if !from.has_port(link.port)
                || !to.accepts_exec()
                || exec.insert((link.from, link.port), link.to).is_some()
            {
                return Err(format!(
                    "Invalid or duplicate execution connection {} {:?} -> {}",
                    link.from, link.port, link.to
                ));
            }
            exec_edges.entry(link.from).or_default().push(link.to);
        }
        for link in &self.data {
            let from = nodes
                .get(&link.from)
                .ok_or_else(|| format!("Missing data source {}", link.from))?;
            let to = nodes
                .get(&link.to)
                .ok_or_else(|| format!("Missing data target {}", link.to))?;
            let expected = to
                .inputs()
                .get(link.input as usize)
                .ok_or_else(|| format!("Invalid data input {} on node {}", link.input, link.to))?;
            if from.output() != Some(*expected)
                || data.insert((link.to, link.input), link.from).is_some()
            {
                return Err(format!(
                    "Incompatible or duplicate data connection {} -> {} input {}",
                    link.from, link.to, link.input
                ));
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
        check_cycles(&exec_edges, &nodes).map_err(|error| format!("Execution links: {error}"))?;
        check_cycles(&data_edges, &nodes).map_err(|error| format!("Data links: {error}"))?;
        Ok(Program { nodes, exec, data })
    }
}

impl Program {
    pub fn handles_object_interaction(&self, object: u64) -> bool {
        self.nodes
            .values()
            .any(|kind| *kind == NodeKind::InteractObject(object))
    }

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
        let boolean = |n, cache: &mut BTreeMap<u32, Value>| -> Result<bool, String> {
            let source = self.data.get(&(id, n)).ok_or("Missing boolean input")?;
            match self.evaluate(*source, state, cache)? {
                Value::Bool(v) => Ok(v),
                _ => Err("Expected boolean".into()),
            }
        };
        let value = match self.nodes.get(&id).ok_or("Missing node")? {
            NodeKind::Number(v) => Value::Number(*v),
            NodeKind::TickCount => Value::Number(state.ticks as f32),
            NodeKind::Bool(v) => Value::Bool(*v),
            NodeKind::GetNumber(slot) => {
                Value::Number(state.number(*slot).ok_or("Invalid variable")?)
            }
            NodeKind::Add => Value::Number(input(0, cache)? + input(1, cache)?),
            NodeKind::Subtract => Value::Number(input(0, cache)? - input(1, cache)?),
            NodeKind::Multiply => Value::Number(input(0, cache)? * input(1, cache)?),
            NodeKind::Divide => {
                let numerator = input(0, cache)?;
                let denominator = input(1, cache)?;
                if denominator == 0. {
                    return Err("Graph division by zero".into());
                }
                Value::Number(numerator / denominator)
            }
            NodeKind::Greater => Value::Bool(input(0, cache)? > input(1, cache)?),
            NodeKind::Not => Value::Bool(!boolean(0, cache)?),
            NodeKind::And => {
                let a = boolean(0, cache)?;
                let b = boolean(1, cache)?;
                Value::Bool(a && b)
            }
            NodeKind::Or => {
                let a = boolean(0, cache)?;
                let b = boolean(1, cache)?;
                Value::Bool(a || b)
            }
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
        let mut session = self.debug_session(event, state)?;
        while let Some(node) = session.next_node() {
            if let Some(trace) = trace.as_mut() {
                trace.push(node);
            }
            session.step()?;
        }
        let (next, signals) = session.finish()?;
        *state = next;
        Ok(signals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_checkpoint_validates_targets_numbers_and_duplicates() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::SetVisible(7),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::SetUiVisible(8),
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::SetSunIntensity,
                },
            ],
            ..Default::default()
        };
        let mut state = GraphState::default();
        state.set_number(3, -0.).unwrap();
        state.ticks = 99;
        state.visibility.insert(7, false);
        state.ui_visibility.insert(8, true);
        state.sun_intensity = Some(2.);
        let text = state.encode_runtime_state().unwrap();
        assert_eq!(
            GraphState::decode_runtime_state(&text, &graph).unwrap(),
            state
        );
        assert!(
            GraphState::decode_runtime_state(&text.replace("object 7", "object 9"), &graph)
                .is_err()
        );
        assert!(GraphState::decode_runtime_state(&format!("{text}ui 8 1\n"), &graph).is_err());
        assert!(
            GraphState::decode_runtime_state(&text.replace("80000000", "7fc00000"), &graph)
                .is_err()
        );
    }

    #[test]
    fn compile_errors_identify_nodes_and_connection_ports() {
        let mut graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 10,
                    kind: NodeKind::Start,
                },
                GraphNode {
                    id: 20,
                    kind: NodeKind::Emit(1),
                },
            ],
            exec: vec![ExecLink {
                from: 10,
                port: ExecPort::Next,
                to: 99,
            }],
            data: vec![],
        };
        assert!(graph.compile().err().unwrap().contains("99"));
        graph.exec[0].to = 20;
        graph.exec.push(ExecLink {
            from: 20,
            port: ExecPort::Next,
            to: 20,
        });
        let error = graph.compile().err().unwrap();
        assert!(error.contains("20") && error.contains("Execution links"));
        graph.exec.pop();
        graph.nodes.push(GraphNode {
            id: 20,
            kind: NodeKind::Tick,
        });
        assert!(graph
            .compile()
            .err()
            .unwrap()
            .contains("Duplicate graph node 20"));
    }

    #[test]
    fn authored_resource_validation_checks_ui_and_locale() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::UiClick(2),
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::SetLocale(crate::locale_id("en").unwrap()),
                },
            ],
            ..Default::default()
        };
        let mut scene = gana_core::Scene::default();
        assert!(graph.validate_scene_references(&scene).is_err());
        let mut button = crate::UiNode::panel(2, Some(1));
        button.content = crate::UiContent::Button("Play".into());
        scene.visual_ui = Some(
            crate::UiDocument {
                nodes: vec![crate::UiNode::panel(1, None), button],
            }
            .encode()
            .unwrap(),
        );
        assert!(graph.validate_scene_references(&scene).is_err());
        scene.localization_catalog = Some(
            crate::LocalizationCatalog::new("en")
                .unwrap()
                .encode()
                .unwrap(),
        );
        graph.validate_scene_references(&scene).unwrap();
        scene.visual_ui = Some(
            crate::UiDocument {
                nodes: vec![crate::UiNode::panel(2, None)],
            }
            .encode()
            .unwrap(),
        );
        assert!(graph
            .validate_scene_references(&scene)
            .unwrap_err()
            .contains("button"));
    }

    #[test]
    fn analysis_follows_both_branches_and_data_dependencies() {
        let graph = Graph {
            nodes: [
                NodeKind::Start,
                NodeKind::Branch,
                NodeKind::Greater,
                NodeKind::GetNumber(3),
                NodeKind::Number(1.0),
                NodeKind::SetNumber(4),
                NodeKind::Number(2.0),
                NodeKind::Emit(9),
                NodeKind::GetNumber(8),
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
                    to: 2,
                },
                ExecLink {
                    from: 2,
                    port: ExecPort::True,
                    to: 6,
                },
                ExecLink {
                    from: 2,
                    port: ExecPort::False,
                    to: 8,
                },
            ],
            data: vec![
                DataLink {
                    from: 3,
                    to: 2,
                    input: 0,
                },
                DataLink {
                    from: 4,
                    to: 3,
                    input: 0,
                },
                DataLink {
                    from: 5,
                    to: 3,
                    input: 1,
                },
                DataLink {
                    from: 7,
                    to: 6,
                    input: 0,
                },
            ],
        };
        let analysis = graph.analyze().unwrap();
        assert_eq!(analysis.event_roots, vec![1]);
        assert_eq!(analysis.reachable_nodes, (1..=8).collect::<Vec<_>>());
        assert_eq!(analysis.unused_nodes, vec![9]);
        assert_eq!(analysis.read_slots, vec![3]);
        assert_eq!(analysis.written_slots, vec![4]);
        let mut invalid = graph;
        invalid.data.pop();
        assert!(invalid.analyze().is_err());
    }

    fn binary_graph(a: NodeKind, b: NodeKind, operation: NodeKind, sink: NodeKind) -> Graph {
        Graph {
            nodes: [NodeKind::Start, a, b, operation, sink, NodeKind::Emit(5)]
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
                    to: 5,
                },
                ExecLink {
                    from: 5,
                    port: if sink == NodeKind::Branch {
                        ExecPort::True
                    } else {
                        ExecPort::Next
                    },
                    to: 6,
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
            ],
        }
    }

    #[test]
    fn math_and_boolean_nodes_execute_and_round_trip() {
        use NodeKind::*;
        for (op, expected) in [(Subtract, 4.), (Multiply, 12.), (Divide, 3.)] {
            let graph = binary_graph(Number(6.), Number(2.), op, SetNumber(0));
            let decoded = Graph::decode(&graph.encode().unwrap()).unwrap();
            let mut state = GraphState::default();
            assert_eq!(
                decoded
                    .compile()
                    .unwrap()
                    .run(GraphEvent::Start, &mut state)
                    .unwrap(),
                vec![5]
            );
            assert_eq!(state.number(0), Some(expected));
        }
        for (op, a, b, expected) in [
            (And, true, false, false),
            (And, true, true, true),
            (Or, false, true, true),
            (Or, false, false, false),
        ] {
            let graph = binary_graph(Bool(a), Bool(b), op, Branch);
            let decoded = Graph::decode(&graph.encode().unwrap()).unwrap();
            let signals = decoded
                .compile()
                .unwrap()
                .run(GraphEvent::Start, &mut GraphState::default())
                .unwrap();
            assert_eq!(!signals.is_empty(), expected);
        }
        let mut graph = binary_graph(Bool(false), Bool(false), Not, Branch);
        graph.data.retain(|l| l.to != 4 || l.input == 0);
        let signals = Graph::decode(&graph.encode().unwrap())
            .unwrap()
            .compile()
            .unwrap()
            .run(GraphEvent::Start, &mut GraphState::default())
            .unwrap();
        assert_eq!(signals, vec![5]);
        let program = binary_graph(Number(1.), Number(0.), Divide, SetNumber(0))
            .compile()
            .unwrap();
        let mut state = GraphState::default();
        assert!(program.run(GraphEvent::Start, &mut state).is_err());
        assert_eq!(state, GraphState::default());
    }

    #[test]
    fn tick_gates_use_committed_ticks_and_validate_intervals() {
        use NodeKind::*;
        let graph = Graph {
            nodes: [
                Tick,
                EveryTicks(2),
                Emit(2),
                Tick,
                AfterTicks(3),
                Emit(3),
                TickCount,
                SetNumber(0),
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
                    to: 2,
                },
                ExecLink {
                    from: 2,
                    port: ExecPort::Next,
                    to: 3,
                },
                ExecLink {
                    from: 4,
                    port: ExecPort::Next,
                    to: 5,
                },
                ExecLink {
                    from: 5,
                    port: ExecPort::Next,
                    to: 6,
                },
                ExecLink {
                    from: 3,
                    port: ExecPort::Next,
                    to: 8,
                },
            ],
            data: vec![DataLink {
                from: 7,
                to: 8,
                input: 0,
            }],
        };
        let program = Graph::decode(&graph.encode().unwrap())
            .unwrap()
            .compile()
            .unwrap();
        let mut state = GraphState::default();
        assert!(program
            .run(GraphEvent::Start, &mut state)
            .unwrap()
            .is_empty());
        assert!(program
            .run(GraphEvent::Tick, &mut state)
            .unwrap()
            .is_empty());
        assert_eq!(program.run(GraphEvent::Tick, &mut state).unwrap(), vec![2]);
        assert_eq!(state.number(0), Some(2.));
        assert_eq!(program.run(GraphEvent::Tick, &mut state).unwrap(), vec![3]);
        assert_eq!(
            program.run(GraphEvent::Tick, &mut state).unwrap(),
            vec![2, 3]
        );
        assert_eq!(state.ticks(), 4);
        let mut invalid = graph;
        invalid.nodes[1].kind = EveryTicks(0);
        assert!(invalid.compile().is_err());
    }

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
