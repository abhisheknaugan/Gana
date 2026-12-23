use crate::{BehaviorNode, BehaviorTree};

/// Authored behavior data for editor operations. Edits validate before committing.
#[derive(Clone)]
pub struct BehaviorDocument {
    nodes: Vec<BehaviorNode>,
}

fn branch(node: &mut BehaviorNode) -> Option<&mut Vec<usize>> {
    match node {
        BehaviorNode::Sequence(c)
        | BehaviorNode::Selector(c)
        | BehaviorNode::ReactiveSelector(c)
        | BehaviorNode::ReactiveSequence(c) => Some(c),
        _ => None,
    }
}

impl BehaviorDocument {
    pub fn new(nodes: Vec<BehaviorNode>) -> Result<Self, String> {
        BehaviorTree::new(nodes.clone())?;
        Ok(Self { nodes })
    }

    pub fn nodes(&self) -> &[BehaviorNode] {
        &self.nodes
    }

    pub fn build(&self) -> Result<BehaviorTree, String> {
        BehaviorTree::new(self.nodes.clone())
    }

    pub fn encode(&self) -> Result<String, String> {
        self.build()?.encode()
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        let tree = BehaviorTree::decode(text)?;
        Self::new(tree.nodes().to_vec())
    }

    fn commit(&mut self, nodes: Vec<BehaviorNode>) -> Result<(), String> {
        BehaviorTree::new(nodes.clone())?;
        self.nodes = nodes;
        Ok(())
    }

    pub fn replace(&mut self, index: usize, node: BehaviorNode) -> Result<(), String> {
        let mut nodes = self.nodes.clone();
        *nodes.get_mut(index).ok_or("Unknown behavior node")? = node;
        self.commit(nodes)
    }

    /// Insert a leaf into a sequence or selector. Existing indices remain stable.
    pub fn insert_leaf(
        &mut self,
        parent: usize,
        position: usize,
        node: BehaviorNode,
    ) -> Result<usize, String> {
        if !node.children().is_empty() {
            return Err("Expected a behavior leaf".into());
        }
        let mut nodes = self.nodes.clone();
        let index = nodes.len();
        let children = nodes
            .get_mut(parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if position > children.len() {
            return Err("Invalid child position".into());
        }
        children.insert(position, index);
        nodes.push(node);
        self.commit(nodes)?;
        Ok(index)
    }

    pub fn reorder(&mut self, parent: usize, from: usize, to: usize) -> Result<(), String> {
        let mut nodes = self.nodes.clone();
        let children = nodes
            .get_mut(parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if from >= children.len() || to >= children.len() {
            return Err("Invalid child position".into());
        }
        let child = children.remove(from);
        children.insert(to, child);
        self.commit(nodes)
    }

    /// Insert a complete authored tree below a branch. Return its new root index.
    pub fn insert_subtree(
        &mut self,
        parent: usize,
        position: usize,
        subtree: &Self,
    ) -> Result<usize, String> {
        let mut nodes = self.nodes.clone();
        let offset = nodes.len();
        let children = nodes
            .get_mut(parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if position > children.len() {
            return Err("Invalid child position".into());
        }
        children.insert(position, offset);
        for mut node in subtree.nodes.clone() {
            if let Some(children) = branch(&mut node) {
                for child in children {
                    *child += offset;
                }
            } else if let BehaviorNode::Invert(child) | BehaviorNode::Repeat { child, .. } =
                &mut node
            {
                *child += offset;
            }
            nodes.push(node);
        }
        self.commit(nodes)?;
        Ok(offset)
    }

    /// Move a child between branches. The destination position is measured after removal.
    pub fn move_child(
        &mut self,
        from_parent: usize,
        position: usize,
        to_parent: usize,
        destination: usize,
    ) -> Result<(), String> {
        let mut nodes = self.nodes.clone();
        let source = nodes
            .get_mut(from_parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if position >= source.len() {
            return Err("Invalid child position".into());
        }
        let child = source.remove(position);
        let target = nodes
            .get_mut(to_parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if destination > target.len() {
            return Err("Invalid child position".into());
        }
        target.insert(destination, child);
        self.commit(nodes)
    }

    /// Remove a subtree and return the old-to-new index map for selection remapping.
    pub fn remove_child(
        &mut self,
        parent: usize,
        position: usize,
    ) -> Result<Vec<Option<usize>>, String> {
        let mut nodes = self.nodes.clone();
        let children = nodes
            .get_mut(parent)
            .and_then(branch)
            .ok_or("Expected a behavior branch")?;
        if position >= children.len() {
            return Err("Invalid child position".into());
        }
        let root = children.remove(position);
        let mut removed = vec![false; nodes.len()];
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            removed[i] = true;
            stack.extend_from_slice(nodes[i].children());
        }
        let mut next = 0;
        let map: Vec<_> = removed
            .iter()
            .map(|&gone| {
                if gone {
                    None
                } else {
                    let i = next;
                    next += 1;
                    Some(i)
                }
            })
            .collect();
        let mut kept = Vec::with_capacity(next);
        for (i, mut node) in nodes.into_iter().enumerate() {
            if map[i].is_none() {
                continue;
            }
            if let Some(children) = branch(&mut node) {
                for child in children {
                    *child = map[*child].ok_or("Removed referenced node")?;
                }
            } else if let BehaviorNode::Invert(child) | BehaviorNode::Repeat { child, .. } =
                &mut node
            {
                *child = map[*child].ok_or("Removed referenced node")?;
            }
            kept.push(node);
        }
        self.commit(kept)?;
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_edits_validate_and_remap_subtrees() {
        let mut doc = BehaviorDocument::new(vec![
            BehaviorNode::Selector(vec![1, 4]),
            BehaviorNode::Sequence(vec![2, 3]),
            BehaviorNode::Condition("visible".into()),
            BehaviorNode::Action("follow".into()),
            BehaviorNode::Action("patrol".into()),
        ])
        .unwrap();
        assert!(doc.replace(1, BehaviorNode::Invert(0)).is_err());
        assert_eq!(doc.nodes()[0].children(), [1, 4]);
        doc.reorder(0, 1, 0).unwrap();
        assert_eq!(doc.nodes()[0].children(), [4, 1]);
        let map = doc.remove_child(0, 1).unwrap();
        assert_eq!(map, [Some(0), None, None, None, Some(1)]);
        assert_eq!(doc.nodes()[0].children(), [1]);
        assert!(doc.remove_child(0, 0).is_err());
        let index = doc.insert_leaf(0, 0, BehaviorNode::Wait(0.5)).unwrap();
        assert_eq!(index, 2);
        assert_eq!(doc.nodes()[0].children(), [2, 1]);
        assert!(doc.build().is_ok());
        let encoded = doc.encode().unwrap();
        assert_eq!(
            BehaviorDocument::decode(&encoded)
                .unwrap()
                .encode()
                .unwrap(),
            encoded
        );
    }

    #[test]
    fn subtree_insertion_and_moves_are_atomic() {
        let mut doc = BehaviorDocument::new(vec![
            BehaviorNode::Sequence(vec![1, 2]),
            BehaviorNode::Action("walk".into()),
            BehaviorNode::Selector(vec![3]),
            BehaviorNode::Action("wait".into()),
        ])
        .unwrap();
        let subtree = BehaviorDocument::new(vec![
            BehaviorNode::Invert(1),
            BehaviorNode::Condition("seen".into()),
        ])
        .unwrap();
        let root = doc.insert_subtree(2, 0, &subtree).unwrap();
        assert_eq!(root, 4);
        assert_eq!(doc.nodes()[root].children(), [5]);
        doc.move_child(0, 0, 2, 2).unwrap();
        assert_eq!(doc.nodes()[0].children(), [2]);
        assert_eq!(doc.nodes()[2].children(), [4, 3, 1]);
        let before = doc.build().unwrap().encode().unwrap();
        assert!(doc.move_child(0, 0, 2, 0).is_err());
        assert_eq!(doc.build().unwrap().encode().unwrap(), before);
    }
}
