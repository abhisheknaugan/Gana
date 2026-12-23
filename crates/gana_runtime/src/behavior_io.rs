use crate::{BehaviorNode, BehaviorTree};
use std::fmt::Write;

const HEADER: &str = "gana-behavior 1";
const MAX_BYTES: usize = 1024 * 1024;

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.len() <= 256
        && !name.chars().any(char::is_control)
}

impl BehaviorTree {
    /// Encode authored nodes only. Runtime execution state is not saved.
    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!("{HEADER}\n");
        for node in self.nodes() {
            let (kind, args) = match node {
                BehaviorNode::Sequence(c) => (
                    "sequence",
                    c.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                BehaviorNode::Selector(c) => (
                    "selector",
                    c.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                BehaviorNode::ReactiveSelector(c) => (
                    "reactive-selector",
                    c.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                BehaviorNode::ReactiveSequence(c) => (
                    "reactive-sequence",
                    c.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                BehaviorNode::Invert(c) => ("invert", c.to_string()),
                BehaviorNode::Repeat { child, count } => ("repeat", format!("{child} {count}")),
                BehaviorNode::Wait(t) => ("wait", t.to_string()),
                BehaviorNode::Condition(n) | BehaviorNode::Action(n) if !valid_name(n) => {
                    return Err("Invalid behavior name".into())
                }
                BehaviorNode::Condition(n) => ("condition", n.clone()),
                BehaviorNode::Action(n) => ("action", n.clone()),
            };
            writeln!(&mut out, "{kind} {args}").map_err(|e| e.to_string())?;
        }
        if out.len() > MAX_BYTES {
            return Err("Behavior file is too large".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Behavior file is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported behavior format".into());
        }
        let mut nodes = Vec::new();
        let invalid = || "Invalid behavior record".to_string();
        for line in lines {
            if nodes.len() >= 4096 {
                return Err(invalid());
            }
            let (kind, args) = line.split_once(' ').ok_or_else(invalid)?;
            let numbers = || {
                args.split_whitespace()
                    .map(|s| s.parse::<usize>().map_err(|_| invalid()))
                    .collect::<Result<Vec<_>, _>>()
            };
            let node = match kind {
                "sequence" => BehaviorNode::Sequence(numbers()?),
                "selector" => BehaviorNode::Selector(numbers()?),
                "reactive-selector" => BehaviorNode::ReactiveSelector(numbers()?),
                "reactive-sequence" => BehaviorNode::ReactiveSequence(numbers()?),
                "invert" => match numbers()?.as_slice() {
                    [child] => BehaviorNode::Invert(*child),
                    _ => return Err(invalid()),
                },
                "repeat" => {
                    let parts: Vec<_> = args.split_whitespace().collect();
                    match parts.as_slice() {
                        [child, count] => BehaviorNode::Repeat {
                            child: child.parse().map_err(|_| invalid())?,
                            count: count.parse().map_err(|_| invalid())?,
                        },
                        _ => return Err(invalid()),
                    }
                }
                "wait" => BehaviorNode::Wait(args.parse().map_err(|_| invalid())?),
                "condition" if valid_name(args) => BehaviorNode::Condition(args.into()),
                "action" if valid_name(args) => BehaviorNode::Action(args.into()),
                _ => return Err(invalid()),
            };
            nodes.push(node);
        }
        Self::new(nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn behavior_documents_round_trip_and_validate() {
        let tree = BehaviorTree::new(vec![
            BehaviorNode::ReactiveSequence(vec![1, 2]),
            BehaviorNode::Condition("Can see target".into()),
            BehaviorNode::Repeat { child: 3, count: 2 },
            BehaviorNode::Wait(0.25),
        ])
        .unwrap();
        let encoded = tree.encode().unwrap();
        let decoded = BehaviorTree::decode(&encoded).unwrap();
        assert_eq!(decoded.encode().unwrap(), encoded);
        assert!(BehaviorTree::decode("gana-behavior 1\ninvert 0\n").is_err());
        assert!(BehaviorTree::decode("gana-behavior 1\nwait NaN\n").is_err());
        assert!(BehaviorTree::decode("gana-behavior 2\naction test\n").is_err());
        let invalid_name = BehaviorTree::new(vec![BehaviorNode::Action("a\nb".into())]).unwrap();
        assert!(invalid_name.encode().is_err());
    }
}
