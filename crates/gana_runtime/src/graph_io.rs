use crate::{DataLink, ExecLink, ExecPort, Graph, GraphNode, NodeKind};
use std::collections::BTreeMap;
use std::fmt::Write;

const HEADER: &str = "gana-graph 1";
const MAX_BYTES: usize = 64 * 1024;

impl Graph {
    /// Encode a validated graph in a versioned, readable format.
    pub fn encode(&self) -> Result<String, String> {
        self.compile()?;
        let mut out = format!("{HEADER}\n");
        let mut nodes = self.nodes.clone();
        nodes.sort_by_key(|n| n.id);
        for node in nodes {
            let kind = match node.kind {
                NodeKind::Start => "start".into(),
                NodeKind::Tick => "tick".into(),
                NodeKind::Interact => "interact".into(),
                NodeKind::InteractObject(v) => format!("interact-object {v}"),
                NodeKind::UiClick(v) => format!("ui-click {v}"),
                NodeKind::CinematicMarker => "cinematic-marker".into(),
                NodeKind::NamedCinematicMarker(v) => format!("named-cinematic-marker {v}"),
                NodeKind::TickCount => "tick-count".into(),
                NodeKind::EveryTicks(v) => format!("every-ticks {v}"),
                NodeKind::AfterTicks(v) => format!("after-ticks {v}"),
                NodeKind::Number(v) => format!("number {v}"),
                NodeKind::Bool(v) => format!("bool {}", u8::from(v)),
                NodeKind::GetNumber(v) => format!("get {v}"),
                NodeKind::Add => "add".into(),
                NodeKind::Subtract => "subtract".into(),
                NodeKind::Multiply => "multiply".into(),
                NodeKind::Divide => "divide".into(),
                NodeKind::Greater => "greater".into(),
                NodeKind::Not => "not".into(),
                NodeKind::And => "and".into(),
                NodeKind::Or => "or".into(),
                NodeKind::SetNumber(v) => format!("set {v}"),
                NodeKind::SetVisible(v) => format!("set-visible {v}"),
                NodeKind::SetSunIntensity => "set-sun-intensity".into(),
                NodeKind::SetUiVisible(v) => format!("set-ui-visible {v}"),
                NodeKind::SetLocale(v) => format!("set-locale {v}"),
                NodeKind::PlaySceneCinematic => "play-scene-cinematic".into(),
                NodeKind::Branch => "branch".into(),
                NodeKind::Emit(v) => format!("emit {v}"),
            };
            writeln!(&mut out, "node {} {kind}", node.id).map_err(|e| e.to_string())?;
        }
        let mut exec = self.exec.clone();
        exec.sort_by_key(|l| (l.from, l.port, l.to));
        for link in exec {
            let port = match link.port {
                ExecPort::Next => "next",
                ExecPort::True => "true",
                ExecPort::False => "false",
            };
            writeln!(&mut out, "exec {} {port} {}", link.from, link.to)
                .map_err(|e| e.to_string())?;
        }
        let mut data = self.data.clone();
        data.sort_by_key(|l| (l.to, l.input, l.from));
        for link in data {
            writeln!(&mut out, "data {} {} {}", link.from, link.to, link.input)
                .map_err(|e| e.to_string())?;
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Graph file is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported graph format".into());
        }
        let mut graph = Self::default();
        let mut positions = BTreeMap::new();
        for line in lines {
            let parts: Vec<_> = line.split_whitespace().collect();
            let invalid = || "Invalid graph record".to_string();
            let number = |s: &str| s.parse::<u32>().map_err(|_| invalid());
            match parts.as_slice() {
                ["node", id, kind @ ..] => {
                    let kind = match kind {
                        ["start"] => NodeKind::Start,
                        ["tick"] => NodeKind::Tick,
                        ["interact"] => NodeKind::Interact,
                        ["interact-object", v] => {
                            NodeKind::InteractObject(v.parse().map_err(|_| invalid())?)
                        }
                        ["ui-click", v] => NodeKind::UiClick(v.parse().map_err(|_| invalid())?),
                        ["cinematic-marker"] => NodeKind::CinematicMarker,
                        ["named-cinematic-marker", v] => {
                            NodeKind::NamedCinematicMarker(v.parse().map_err(|_| invalid())?)
                        }
                        ["tick-count"] => NodeKind::TickCount,
                        ["every-ticks", v] => NodeKind::EveryTicks(number(v)?),
                        ["after-ticks", v] => NodeKind::AfterTicks(number(v)?),
                        ["number", v] => NodeKind::Number(v.parse().map_err(|_| invalid())?),
                        ["bool", "0"] => NodeKind::Bool(false),
                        ["bool", "1"] => NodeKind::Bool(true),
                        ["get", v] => NodeKind::GetNumber(v.parse().map_err(|_| invalid())?),
                        ["set", v] => NodeKind::SetNumber(v.parse().map_err(|_| invalid())?),
                        ["set-visible", v] => {
                            NodeKind::SetVisible(v.parse().map_err(|_| invalid())?)
                        }
                        ["set-sun-intensity"] => NodeKind::SetSunIntensity,
                        ["set-ui-visible", v] => {
                            NodeKind::SetUiVisible(v.parse().map_err(|_| invalid())?)
                        }
                        ["set-locale", v] => NodeKind::SetLocale(v.parse().map_err(|_| invalid())?),
                        ["add"] => NodeKind::Add,
                        ["subtract"] => NodeKind::Subtract,
                        ["multiply"] => NodeKind::Multiply,
                        ["divide"] => NodeKind::Divide,
                        ["greater"] => NodeKind::Greater,
                        ["not"] => NodeKind::Not,
                        ["and"] => NodeKind::And,
                        ["or"] => NodeKind::Or,
                        ["play-scene-cinematic"] => NodeKind::PlaySceneCinematic,
                        ["branch"] => NodeKind::Branch,
                        ["emit", v] => NodeKind::Emit(number(v)?),
                        _ => return Err(invalid()),
                    };
                    graph.nodes.push(GraphNode {
                        id: number(id)?,
                        kind,
                    });
                }
                ["exec", from, port, to] => graph.exec.push(ExecLink {
                    from: number(from)?,
                    to: number(to)?,
                    port: match *port {
                        "next" => ExecPort::Next,
                        "true" => ExecPort::True,
                        "false" => ExecPort::False,
                        _ => return Err(invalid()),
                    },
                }),
                ["data", from, to, input] => graph.data.push(DataLink {
                    from: number(from)?,
                    to: number(to)?,
                    input: input.parse().map_err(|_| invalid())?,
                }),
                ["position", id, x, y] => {
                    let id = number(id)?;
                    let x: f32 = x.parse().map_err(|_| invalid())?;
                    let y: f32 = y.parse().map_err(|_| invalid())?;
                    if ![x, y].iter().all(|v| v.is_finite() && v.abs() <= 10000.)
                        || positions.insert(id, [x, y]).is_some()
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        }
        graph.compile()?;
        if positions
            .keys()
            .any(|id| !graph.nodes.iter().any(|n| n.id == *id))
        {
            return Err("Position references a missing node".into());
        }
        Ok(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_files_round_trip_and_reject_invalid_records() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Start,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Emit(7),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 2,
            }],
            data: vec![],
        };
        assert_eq!(Graph::decode(&graph.encode().unwrap()).unwrap(), graph);
        assert!(Graph::decode("gana-graph 2\n").is_err());
        assert!(Graph::decode("gana-graph 1\nnode 1 number NaN\n").is_err());
        assert!(Graph::decode("gana-graph 1\nexec 1 next 2\n").is_err());
    }
}
