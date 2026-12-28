//! Names for the nodes that have an interface of their own, so a form keeps
//! its focus and a card stays folded while text around it moves.

use posto_richtext::model::{Node, NodeKind};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u64);

struct Named {
    id: NodeId,
    position: usize,
    kind: NodeKind,
    name: String,
    /// Kept for its address to stay its own.
    node: Arc<Node>,
}

#[derive(Default)]
pub struct NodeIds {
    nodes: Vec<Named>,
    by_position: BTreeMap<usize, NodeId>,
    next: u64,
}

impl NodeIds {
    /// Matches the document's nodes with the ones already named. A node that
    /// wasn't edited is still the same one, wherever it is now. Of the others,
    /// those before and after the part that changed keep their names, and so do
    /// those in it when none came or went.
    pub fn update(&mut self, doc: &Node) {
        let mut found = Vec::new();
        collect(doc, 0, &mut found);
        let before = std::mem::take(&mut self.nodes);
        let mut known: HashMap<*const Node, Option<usize>> = HashMap::new();
        for (index, node) in before.iter().enumerate() {
            // Not when it's there more than once, as after duplicating it.
            let once = known.entry(Arc::as_ptr(&node.node));
            once.and_modify(|index| *index = None)
                .or_insert(Some(index));
        }
        let mut times: HashMap<*const Node, usize> = HashMap::new();
        for node in &found {
            *times.entry(Arc::as_ptr(&node.node)).or_default() += 1;
        }
        let mut names: Vec<Option<NodeId>> = vec![None; found.len()];
        let mut gone = vec![false; before.len()];
        for (index, node) in found.iter().enumerate() {
            let same = Arc::as_ptr(&node.node);
            if let Some(Some(old)) = known.get(&same).filter(|_| times[&same] == 1) {
                names[index] = Some(before[*old].id);
                gone[*old] = true;
            }
        }
        let before: Vec<_> = before
            .into_iter()
            .zip(gone)
            .filter_map(|(node, gone)| (!gone).then_some(node))
            .collect();
        let edited: Vec<usize> = (0..found.len())
            .filter(|index| names[*index].is_none())
            .collect();
        let same = |a: &Named, index: &usize| {
            let b = &found[*index];
            a.kind == b.kind && a.name == b.name
        };
        let head = before
            .iter()
            .zip(&edited)
            .take_while(|(a, b)| same(a, b))
            .count();
        let rest = before.len().min(edited.len()) - head;
        let tail = before
            .iter()
            .rev()
            .zip(edited.iter().rev())
            .take(rest)
            .take_while(|(a, b)| same(a, b))
            .count();
        let (count, unchanged) = (edited.len(), before.len() == edited.len());
        for (index, at) in edited.into_iter().enumerate() {
            let old = if index < head || unchanged {
                Some(index)
            } else if count - index <= tail {
                Some(before.len() - (count - index))
            } else {
                None
            };
            let old = old.map(|old| &before[old]);
            names[at] = old
                .filter(|old| old.kind == found[at].kind)
                .map(|old| old.id);
        }
        for (node, name) in found.iter_mut().zip(names) {
            node.id = name.unwrap_or_else(|| {
                self.next += 1;
                NodeId(self.next)
            });
        }
        self.by_position = found.iter().map(|node| (node.position, node.id)).collect();
        self.nodes = found;
    }

    /// Has the next document's nodes named anew.
    pub fn forget(&mut self) {
        self.nodes.clear();
    }

    pub fn at(&self, position: usize) -> Option<NodeId> {
        self.by_position.get(&position).copied()
    }

    /// The names of the nodes in this part of the document.
    pub fn within(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = NodeId> + '_ {
        self.by_position.range(range).map(|(_, id)| *id)
    }

    /// The last name that was given out.
    pub fn newest(&self) -> NodeId {
        NodeId(self.next)
    }

    pub fn position(&self, id: NodeId) -> Option<usize> {
        self.nodes
            .iter()
            .find(|node| node.id == id)
            .map(|node| node.position)
    }
}

fn collect(parent: &Node, start: usize, found: &mut Vec<Named>) {
    let mut position = start;
    for node in &parent.content {
        if matches!(
            node.kind,
            NodeKind::Image
                | NodeKind::BlockImage
                | NodeKind::MdxComponent
                | NodeKind::RawBlock
                | NodeKind::RawInline
                | NodeKind::HtmlBlock
                | NodeKind::HtmlInline
        ) {
            let name = node.attrs.get("name").and_then(|name| name.as_str());
            found.push(Named {
                id: NodeId(0),
                position,
                kind: node.kind,
                name: name.unwrap_or_default().to_string(),
                node: node.clone(),
            });
        }
        collect(node, position + 1, found);
        position += node.node_size();
    }
}

#[cfg(test)]
mod tests {
    use super::NodeIds;
    use posto_richtext::markdown::{parse, BodySyntax};

    fn doc(markdown: &str) -> std::sync::Arc<posto_richtext::model::Node> {
        parse(markdown, &BodySyntax::MDX)
    }

    fn ids(ids: &NodeIds) -> Vec<u64> {
        ids.nodes.iter().map(|node| node.id.0).collect()
    }

    #[test]
    fn nodes_keep_their_names_while_text_moves_them() {
        let mut names = NodeIds::default();
        names.update(&doc("one\n\n<A />\n\n<B />"));
        let first = ids(&names);
        names.update(&doc("one and more\n\n<A />\n\n<B />"));
        assert_eq!(ids(&names), first);
    }

    #[test]
    fn a_moved_node_keeps_its_name() {
        let first_doc = doc("<A />\n\n<A />\n\n<A />");
        let mut names = NodeIds::default();
        names.update(&first_doc);
        let first = ids(&names);
        // The first goes between the other two.
        let mut moved = posto_richtext::model::Node::clone(&first_doc);
        moved.content.swap(0, 1);
        names.update(&moved);
        assert_eq!(ids(&names)[..3], [first[1], first[0], first[2]]);
        // And back, as undo does it.
        names.update(&first_doc);
        assert_eq!(ids(&names), first);
        // A copy gets a name of its own.
        let mut copied = posto_richtext::model::Node::clone(&first_doc);
        copied.content.insert(1, copied.content[0].clone());
        names.update(&copied);
        let now = ids(&names);
        assert_eq!((now[0], &now[2..4]), (first[0], &first[1..3]));
        assert!(!first.contains(&now[1]));
    }

    #[test]
    fn a_new_node_leaves_its_neighbors_alone() {
        let mut names = NodeIds::default();
        names.update(&doc("<A />\n\n<C />"));
        let first = ids(&names);
        names.update(&doc("<A />\n\n<B />\n\n<C />"));
        let now = ids(&names);
        assert_eq!((now[0], now[2]), (first[0], first[1]));
        assert!(!first.contains(&now[1]));
        names.update(&doc("<A />\n\n<C />"));
        assert_eq!(ids(&names), first);
    }
}
