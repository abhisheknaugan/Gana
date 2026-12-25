use crate::{BehaviorContext, BehaviorStatus, GraphState, GRAPH_VARIABLES};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphComparison {
    Less,
    Greater,
    Equal,
}

#[derive(Clone, Copy)]
struct GraphCondition {
    slot: u16,
    comparison: GraphComparison,
    value: f32,
}

/// Maps behavior conditions to numeric variables written by visual scripts.
#[derive(Clone, Default)]
pub struct GraphBehaviorBindings {
    conditions: BTreeMap<String, GraphCondition>,
}

impl GraphBehaviorBindings {
    pub fn bind_condition(
        &mut self,
        name: &str,
        slot: u16,
        comparison: GraphComparison,
        value: f32,
    ) -> Result<(), String> {
        if name.trim().is_empty()
            || name.len() > 256
            || name.chars().any(char::is_control)
            || usize::from(slot) >= GRAPH_VARIABLES
            || !value.is_finite()
            || (self.conditions.len() >= 4096 && !self.conditions.contains_key(name))
        {
            return Err("Invalid graph behavior condition".into());
        }
        self.conditions.insert(
            name.into(),
            GraphCondition {
                slot,
                comparison,
                value,
            },
        );
        Ok(())
    }

    /// Encode conditions in sorted order with exact floating-point values.
    pub fn encode(&self) -> String {
        let mut out = String::from("gana-graph-behavior 1\n");
        for (name, condition) in &self.conditions {
            let comparison = match condition.comparison {
                GraphComparison::Less => "lt",
                GraphComparison::Greater => "gt",
                GraphComparison::Equal => "eq",
            };
            write!(
                &mut out,
                "condition {} {} {:08x} ",
                condition.slot,
                comparison,
                condition.value.to_bits()
            )
            .unwrap();
            for byte in name.as_bytes() {
                write!(&mut out, "{byte:02x}").unwrap();
            }
            out.push('\n');
        }
        out
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > 3 * 1024 * 1024 {
            return Err("Graph behavior bindings are too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some("gana-graph-behavior 1") {
            return Err("Unsupported graph behavior bindings".into());
        }
        let mut bindings = Self::default();
        for line in lines {
            let fields: Vec<_> = line.split_whitespace().collect();
            let ["condition", slot, comparison, bits, name] = fields.as_slice() else {
                return Err("Invalid graph behavior condition".into());
            };
            let comparison = match *comparison {
                "lt" => GraphComparison::Less,
                "gt" => GraphComparison::Greater,
                "eq" => GraphComparison::Equal,
                _ => return Err("Invalid graph behavior comparison".into()),
            };
            if bits.len() != 8 || name.len() > 512 || name.len() % 2 != 0 || !name.is_ascii() {
                return Err("Invalid graph behavior encoding".into());
            }
            let bytes = (0..name.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&name[i..i + 2], 16))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Invalid graph behavior name")?;
            let name = String::from_utf8(bytes).map_err(|_| "Invalid graph behavior name")?;
            if bindings.conditions.contains_key(&name) {
                return Err("Duplicate graph behavior condition".into());
            }
            let slot = slot.parse().map_err(|_| "Invalid graph behavior slot")?;
            let bits = u32::from_str_radix(bits, 16).map_err(|_| "Invalid graph behavior value")?;
            bindings.bind_condition(&name, slot, comparison, f32::from_bits(bits))?;
        }
        Ok(bindings)
    }

    pub fn evaluate(&self, name: &str, graph: &GraphState) -> Option<bool> {
        let condition = self.conditions.get(name)?;
        let value = graph.number(condition.slot)?;
        Some(match condition.comparison {
            GraphComparison::Less => value < condition.value,
            GraphComparison::Greater => value > condition.value,
            GraphComparison::Equal => value == condition.value,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.conditions.keys().map(String::as_str)
    }

    /// Numeric slots read by authored conditions, in condition-name order.
    pub fn slots(&self) -> impl Iterator<Item = (&str, u16)> {
        self.conditions
            .iter()
            .map(|(name, condition)| (name.as_str(), condition.slot))
    }
}

/// Reads a graph state snapshot and delegates other behavior callbacks.
pub struct GraphBehaviorContext<'a, C> {
    pub graph: &'a GraphState,
    pub bindings: &'a GraphBehaviorBindings,
    pub fallback: &'a mut C,
}

impl<C: BehaviorContext> BehaviorContext for GraphBehaviorContext<'_, C> {
    fn condition(&mut self, name: &str) -> bool {
        self.bindings
            .evaluate(name, self.graph)
            .unwrap_or_else(|| self.fallback.condition(name))
    }

    fn action(&mut self, name: &str, elapsed: f64) -> BehaviorStatus {
        self.fallback.action(name, elapsed)
    }

    fn abort(&mut self, name: &str) {
        self.fallback.abort(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BehaviorNode, BehaviorTree, DataLink, ExecLink, ExecPort, Graph, GraphEvent, GraphNode,
        NodeKind,
    };

    #[derive(Default)]
    struct Actions(usize);
    impl BehaviorContext for Actions {
        fn condition(&mut self, name: &str) -> bool {
            name == "fallback"
        }
        fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
            self.0 += 1;
            BehaviorStatus::Success
        }
    }

    #[test]
    fn visual_script_variables_drive_behavior_conditions() {
        let graph = Graph {
            nodes: vec![
                GraphNode {
                    id: 1,
                    kind: NodeKind::Tick,
                },
                GraphNode {
                    id: 2,
                    kind: NodeKind::Number(0.75),
                },
                GraphNode {
                    id: 3,
                    kind: NodeKind::SetNumber(0),
                },
            ],
            exec: vec![ExecLink {
                from: 1,
                port: ExecPort::Next,
                to: 3,
            }],
            data: vec![DataLink {
                from: 2,
                to: 3,
                input: 0,
            }],
        }
        .compile()
        .unwrap();
        let mut state = GraphState::default();
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("alert", 0, GraphComparison::Greater, 0.5)
            .unwrap();
        assert!(bindings
            .bind_condition("bad", u16::MAX, GraphComparison::Equal, 0.)
            .is_err());
        assert!(bindings
            .bind_condition("bad", 1, GraphComparison::Equal, f32::NAN)
            .is_err());
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::Sequence(vec![1, 2, 3]),
            BehaviorNode::Condition("alert".into()),
            BehaviorNode::Condition("fallback".into()),
            BehaviorNode::Action("investigate".into()),
        ])
        .unwrap();
        let mut actions = Actions::default();
        assert_eq!(
            tree.tick(
                0.1,
                &mut GraphBehaviorContext {
                    graph: &state,
                    bindings: &bindings,
                    fallback: &mut actions
                }
            )
            .unwrap(),
            BehaviorStatus::Failure
        );
        graph.run(GraphEvent::Tick, &mut state).unwrap();
        assert_eq!(
            tree.tick(
                0.1,
                &mut GraphBehaviorContext {
                    graph: &state,
                    bindings: &bindings,
                    fallback: &mut actions
                }
            )
            .unwrap(),
            BehaviorStatus::Success
        );
        assert_eq!(actions.0, 1);
    }
}

#[cfg(test)]
mod codec_tests {
    use super::*;

    #[test]
    fn graph_bindings_roundtrip_unicode_and_reject_invalid_data() {
        let mut bindings = GraphBehaviorBindings::default();
        bindings
            .bind_condition("警戒 level", 3, GraphComparison::Greater, -0.0)
            .unwrap();
        bindings
            .bind_condition("ready", 0, GraphComparison::Equal, 0.75)
            .unwrap();
        let text = bindings.encode();
        assert_eq!(GraphBehaviorBindings::decode(&text).unwrap().encode(), text);
        let duplicate = format!("{text}condition 0 eq 3f800000 7265616479\n");
        assert!(GraphBehaviorBindings::decode(&duplicate).is_err());
        for line in [
            "condition 65535 eq 00000000 61",
            "condition 0 eq 7fc00000 61",
            "condition 0 eq 00000000 ff",
            "condition 0 xx 00000000 61",
            "condition 0 eq 00000000 6",
        ] {
            assert!(
                GraphBehaviorBindings::decode(&format!("gana-graph-behavior 1\n{line}\n")).is_err()
            );
        }
    }
}
