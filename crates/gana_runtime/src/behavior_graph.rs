use crate::{BehaviorContext, BehaviorStatus, GraphState, GRAPH_VARIABLES};
use std::collections::BTreeMap;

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
