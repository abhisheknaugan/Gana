#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BehaviorStatus {
    Running,
    Success,
    Failure,
}

#[derive(Clone, Debug)]
pub enum BehaviorNode {
    Sequence(Vec<usize>),
    Selector(Vec<usize>),
    ReactiveSelector(Vec<usize>),
    ReactiveSequence(Vec<usize>),
    Invert(usize),
    Repeat { child: usize, count: u32 },
    Wait(f64),
    Condition(String),
    Action(String),
}

impl BehaviorNode {
    pub fn children(&self) -> &[usize] {
        match self {
            Self::Sequence(c)
            | Self::Selector(c)
            | Self::ReactiveSelector(c)
            | Self::ReactiveSequence(c) => c,
            Self::Invert(c) | Self::Repeat { child: c, .. } => std::slice::from_ref(c),
            _ => &[],
        }
    }
}

/// A node's position in the authored hierarchy, in depth-first order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BehaviorNodeInfo {
    pub node: usize,
    pub parent: Option<usize>,
    pub depth: usize,
}

pub trait BehaviorContext {
    fn condition(&mut self, name: &str) -> bool;
    fn action(&mut self, name: &str, elapsed: f64) -> BehaviorStatus;
    fn abort(&mut self, _name: &str) {}
}

#[derive(Clone, Copy, Default)]
struct State {
    cursor: usize,
    repeats: u32,
    waited: f64,
    active: bool,
    last: Option<BehaviorStatus>,
}

/// Read-only execution state for a behavior debugger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BehaviorNodeDebug {
    pub node: usize,
    pub status: Option<BehaviorStatus>,
    pub active: bool,
    pub child_cursor: usize,
    pub repeats: u32,
    pub waited: f64,
}

/// A validated, memoryful behavior tree. Node zero is the root.
#[derive(Clone)]
pub struct BehaviorTree {
    nodes: Vec<BehaviorNode>,
    states: Vec<State>,
}

/// Runtime state tied to an exact authored tree definition.
#[derive(Clone)]
pub struct BehaviorCheckpoint {
    definition: String,
    states: Vec<State>,
}

impl BehaviorCheckpoint {
    pub fn definition(&self) -> &str {
        &self.definition
    }
}

impl BehaviorTree {
    pub fn new(nodes: Vec<BehaviorNode>) -> Result<Self, String> {
        if nodes.is_empty() || nodes.len() > 4096 {
            return Err("Invalid behavior tree size".into());
        }
        let mut seen = vec![false; nodes.len()];
        let mut stack = vec![(0, 0)];
        while let Some((i, depth)) = stack.pop() {
            if i >= nodes.len() || seen[i] || depth > 64 {
                return Err("Invalid behavior tree hierarchy".into());
            }
            seen[i] = true;
            match &nodes[i] {
                BehaviorNode::Sequence(c)
                | BehaviorNode::Selector(c)
                | BehaviorNode::ReactiveSelector(c)
                | BehaviorNode::ReactiveSequence(c) => {
                    if c.is_empty() {
                        return Err("Empty behavior branch".into());
                    }
                    stack.extend(c.iter().map(|&n| (n, depth + 1)));
                }
                BehaviorNode::Invert(c) | BehaviorNode::Repeat { child: c, .. } => {
                    stack.push((*c, depth + 1))
                }
                BehaviorNode::Wait(t) if !t.is_finite() || *t < 0. => {
                    return Err("Invalid wait duration".into())
                }
                BehaviorNode::Condition(n) | BehaviorNode::Action(n) if n.is_empty() => {
                    return Err("Empty behavior name".into())
                }
                _ => {}
            }
        }
        if seen.iter().any(|v| !v) {
            return Err("Unreachable behavior node".into());
        }
        let states = vec![State::default(); nodes.len()];
        Ok(Self { nodes, states })
    }
    pub fn status(&self, node: usize) -> Option<BehaviorStatus> {
        self.states.get(node).and_then(|s| s.last)
    }

    pub fn nodes(&self) -> &[BehaviorNode] {
        &self.nodes
    }

    pub fn checkpoint(&self) -> Result<BehaviorCheckpoint, String> {
        Ok(BehaviorCheckpoint {
            definition: self.encode()?,
            states: self.states.clone(),
        })
    }

    /// Cancel current actions before restoring. Gameplay must restore any action
    /// side effects separately; actions are called again on the next tick.
    pub fn restore(
        &mut self,
        checkpoint: &BehaviorCheckpoint,
        context: &mut impl BehaviorContext,
    ) -> Result<(), String> {
        if self.encode()? != checkpoint.definition {
            return Err("Behavior checkpoint belongs to another definition".into());
        }
        self.reset(context);
        self.states.clone_from(&checkpoint.states);
        Ok(())
    }

    pub fn structure(&self) -> Vec<BehaviorNodeInfo> {
        let mut result = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![BehaviorNodeInfo {
            node: 0,
            parent: None,
            depth: 0,
        }];
        while let Some(info) = stack.pop() {
            result.push(info);
            stack.extend(self.nodes[info.node].children().iter().rev().map(|&node| {
                BehaviorNodeInfo {
                    node,
                    parent: Some(info.node),
                    depth: info.depth + 1,
                }
            }));
        }
        result
    }
    pub fn debug_nodes(&self) -> Vec<BehaviorNodeDebug> {
        self.states
            .iter()
            .enumerate()
            .map(|(node, s)| BehaviorNodeDebug {
                node,
                status: s.last,
                active: s.active,
                child_cursor: s.cursor,
                repeats: s.repeats,
                waited: s.waited,
            })
            .collect()
    }
    pub fn reset(&mut self, context: &mut impl BehaviorContext) {
        for (i, state) in self.states.iter_mut().enumerate() {
            if state.active {
                if let BehaviorNode::Action(name) = &self.nodes[i] {
                    context.abort(name);
                }
            }
            *state = State::default();
        }
    }
    fn clear_subtree(&mut self, root: usize, context: &mut impl BehaviorContext) {
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            match &self.nodes[i] {
                BehaviorNode::Sequence(c)
                | BehaviorNode::Selector(c)
                | BehaviorNode::ReactiveSelector(c)
                | BehaviorNode::ReactiveSequence(c) => stack.extend(c),
                BehaviorNode::Invert(c) | BehaviorNode::Repeat { child: c, .. } => stack.push(*c),
                BehaviorNode::Action(name) if self.states[i].active => context.abort(name),
                _ => {}
            }
            self.states[i] = State::default();
        }
    }
    fn tick_node(
        &mut self,
        i: usize,
        dt: f64,
        remaining: &mut f64,
        budget: &mut usize,
        context: &mut impl BehaviorContext,
    ) -> BehaviorStatus {
        use BehaviorStatus::*;
        if *budget == 0 {
            return Running;
        }
        *budget -= 1;
        let status = match self.nodes[i].clone() {
            BehaviorNode::Condition(name) => {
                if context.condition(&name) {
                    Success
                } else {
                    Failure
                }
            }
            BehaviorNode::Action(name) => {
                let s = context.action(&name, dt.min(*remaining));
                self.states[i].active = s == Running;
                s
            }
            BehaviorNode::Wait(duration) => {
                let consume = (duration - self.states[i].waited).max(0.).min(*remaining);
                self.states[i].waited += consume;
                *remaining -= consume;
                if self.states[i].waited >= duration {
                    Success
                } else {
                    Running
                }
            }
            BehaviorNode::Invert(child) => {
                match self.tick_node(child, dt, remaining, budget, context) {
                    Success => Failure,
                    Failure => Success,
                    Running => Running,
                }
            }
            BehaviorNode::Sequence(children) | BehaviorNode::Selector(children) => {
                let sequence = matches!(self.nodes[i], BehaviorNode::Sequence(_));
                let mut result = if sequence { Success } else { Failure };
                while self.states[i].cursor < children.len() {
                    let child = children[self.states[i].cursor];
                    let s = self.tick_node(child, dt, remaining, budget, context);
                    if s == Running || (sequence && s == Failure) || (!sequence && s == Success) {
                        result = s;
                        break;
                    }
                    self.states[i].cursor += 1;
                }
                result
            }
            BehaviorNode::ReactiveSelector(children) | BehaviorNode::ReactiveSequence(children) => {
                let sequence = matches!(self.nodes[i], BehaviorNode::ReactiveSequence(_));
                let previous =
                    (self.states[i].last == Some(Running)).then_some(self.states[i].cursor);
                let mut result = if sequence { Success } else { Failure };
                for (index, &child) in children.iter().enumerate() {
                    let status = self.tick_node(child, dt, remaining, budget, context);
                    if (sequence && status == Success) || (!sequence && status == Failure) {
                        self.clear_subtree(child, context);
                        continue;
                    }
                    if let Some(old) = previous.filter(|&old| old != index) {
                        self.clear_subtree(children[old], context);
                    }
                    self.states[i].cursor = index;
                    result = status;
                    break;
                }
                if (sequence && result == Success) || (!sequence && result == Failure) {
                    if let Some(old) = previous {
                        self.clear_subtree(children[old], context);
                    }
                }
                result
            }
            BehaviorNode::Repeat { child, count } => {
                let mut result = Success;
                while self.states[i].repeats < count {
                    let s = self.tick_node(child, dt, remaining, budget, context);
                    if s != Success {
                        result = s;
                        break;
                    }
                    self.states[i].repeats += 1;
                    if self.states[i].repeats < count {
                        self.clear_subtree(child, context);
                    }
                }
                result
            }
        };
        self.states[i].last = Some(status);
        status
    }
    /// A terminal root restarts on the next tick. The operation budget bounds
    /// immediate repeats and large trees to 4096 node visits per tick.
    pub fn tick(
        &mut self,
        elapsed: f64,
        context: &mut impl BehaviorContext,
    ) -> Result<BehaviorStatus, String> {
        if !elapsed.is_finite() || elapsed < 0. {
            return Err("Invalid behavior delta".into());
        }
        if matches!(
            self.states[0].last,
            Some(BehaviorStatus::Success | BehaviorStatus::Failure)
        ) {
            self.reset(context);
        }
        let mut remaining = elapsed;
        let mut budget = 4096;
        Ok(self.tick_node(0, elapsed, &mut remaining, &mut budget, context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Context {
        calls: usize,
        aborted: usize,
    }
    impl BehaviorContext for Context {
        fn condition(&mut self, name: &str) -> bool {
            name == "yes"
        }
        fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
            self.calls += 1;
            BehaviorStatus::Running
        }
        fn abort(&mut self, _: &str) {
            self.aborted += 1;
        }
    }
    #[test]
    fn sequence_waits_and_aborts_running_action() {
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::Sequence(vec![1, 2, 3]),
            BehaviorNode::Condition("yes".into()),
            BehaviorNode::Wait(1.),
            BehaviorNode::Action("move".into()),
        ])
        .unwrap();
        let mut ctx = Context::default();
        assert_eq!(tree.tick(0.5, &mut ctx).unwrap(), BehaviorStatus::Running);
        assert_eq!(ctx.calls, 0);
        assert_eq!(tree.debug_nodes()[2].waited, 0.5);
        tree.tick(0.5, &mut ctx).unwrap();
        assert_eq!(ctx.calls, 1);
        assert!(tree.debug_nodes()[3].active);
        tree.reset(&mut ctx);
        assert_eq!(ctx.aborted, 1);
        assert!(tree.debug_nodes().iter().all(|n| n.status.is_none()));
    }
    #[test]
    fn rejects_cycles_and_bounds_repeats() {
        assert!(BehaviorTree::new(vec![BehaviorNode::Invert(0)]).is_err());
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::Repeat {
                child: 1,
                count: u32::MAX,
            },
            BehaviorNode::Condition("yes".into()),
        ])
        .unwrap();
        assert_eq!(
            tree.tick(0., &mut Context::default()).unwrap(),
            BehaviorStatus::Running
        );
    }

    #[test]
    fn reactive_selector_interrupts_lower_priority_action() {
        struct ReactiveContext {
            alert: bool,
            aborted: Vec<String>,
        }
        impl BehaviorContext for ReactiveContext {
            fn condition(&mut self, _: &str) -> bool {
                self.alert
            }
            fn action(&mut self, _: &str, _: f64) -> BehaviorStatus {
                BehaviorStatus::Running
            }
            fn abort(&mut self, name: &str) {
                self.aborted.push(name.into());
            }
        }
        let mut tree = BehaviorTree::new(vec![
            BehaviorNode::ReactiveSelector(vec![1, 4]),
            BehaviorNode::ReactiveSequence(vec![2, 3]),
            BehaviorNode::Condition("alert".into()),
            BehaviorNode::Action("investigate".into()),
            BehaviorNode::Action("patrol".into()),
        ])
        .unwrap();
        let mut ctx = ReactiveContext {
            alert: false,
            aborted: vec![],
        };
        assert_eq!(tree.tick(0.1, &mut ctx).unwrap(), BehaviorStatus::Running);
        ctx.alert = true;
        assert_eq!(tree.tick(0.1, &mut ctx).unwrap(), BehaviorStatus::Running);
        assert_eq!(ctx.aborted, ["patrol"]);
        ctx.alert = false;
        tree.tick(0.1, &mut ctx).unwrap();
        assert_eq!(ctx.aborted, ["patrol", "investigate"]);
    }

    #[test]
    fn structure_preserves_authored_order_and_parent_links() {
        let tree = BehaviorTree::new(vec![
            BehaviorNode::Selector(vec![3, 1]),
            BehaviorNode::Invert(2),
            BehaviorNode::Condition("visible".into()),
            BehaviorNode::Action("patrol".into()),
        ])
        .unwrap();
        assert_eq!(
            tree.structure(),
            vec![
                BehaviorNodeInfo {
                    node: 0,
                    parent: None,
                    depth: 0
                },
                BehaviorNodeInfo {
                    node: 3,
                    parent: Some(0),
                    depth: 1
                },
                BehaviorNodeInfo {
                    node: 1,
                    parent: Some(0),
                    depth: 1
                },
                BehaviorNodeInfo {
                    node: 2,
                    parent: Some(1),
                    depth: 2
                },
            ]
        );
        assert!(matches!(&tree.nodes()[3], BehaviorNode::Action(name) if name == "patrol"));
    }

    #[test]
    fn checkpoint_restores_wait_and_rejects_other_definitions() {
        let mut tree = BehaviorTree::new(vec![BehaviorNode::Wait(1.)]).unwrap();
        let mut ctx = Context::default();
        tree.tick(0.25, &mut ctx).unwrap();
        let checkpoint = tree.checkpoint().unwrap();
        tree.tick(0.5, &mut ctx).unwrap();
        tree.restore(&checkpoint, &mut ctx).unwrap();
        assert_eq!(tree.debug_nodes()[0].waited, 0.25);
        assert_eq!(tree.tick(0.75, &mut ctx).unwrap(), BehaviorStatus::Success);
        let mut other = BehaviorTree::new(vec![BehaviorNode::Wait(2.)]).unwrap();
        assert!(other.restore(&checkpoint, &mut ctx).is_err());
        assert!(other.status(0).is_none());
    }
}
#[path = "behavior_state_io.rs"]
mod state_io;
