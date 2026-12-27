//! Names for the nodes that have an interface of their own, so a form keeps
//! its focus and a card stays folded while text around it moves.

use posto_richtext::model::{Node, NodeKind};
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u64);

#[derive(Clone, PartialEq)]
struct Named {
    id: NodeId,
    position: usize,
    kind: NodeKind,
    name: String,
}

#[derive(Default)]
pub struct NodeIds {
    nodes: Vec<Named>,
    by_position: BTreeMap<usize, NodeId>,
    next: u64,
}

impl NodeIds {
    /// Matches the document's nodes with the ones already named: those before
    /// and after the part that changed keep their names, and so do those in
    /// it when none came or went.
    pub fn update(&mut self, doc: &Node) {
        let mut found = Vec::new();
        collect(doc, 0, &mut found);
        let same = |a: &Named, b: &Named| a.kind == b.kind && a.name == b.name;
        let before = std::mem::take(&mut self.nodes);
        let head = before
            .iter()
            .zip(&found)
            .take_while(|(a, b)| same(a, b))
            .count();
        let rest = before.len().min(found.len()) - head;
        let tail = before
            .iter()
            .rev()
            .zip(found.iter().rev())
            .take(rest)
            .take_while(|(a, b)| same(a, b))
            .count();
        let (count, unchanged) = (found.len(), before.len() == found.len());
        for (index, node) in found.iter_mut().enumerate() {
            let old = if index < head || unchanged {
                Some(index)
            } else if count - index <= tail {
                Some(before.len() - (count - index))
            } else {
                None
            };
            node.id = match old
                .map(|old| &before[old])
                .filter(|old| old.kind == node.kind)
            {
                Some(old) => old.id,
                None => {
                    self.next += 1;
                    NodeId(self.next)
                }
            };
        }
        self.by_position = found.iter().map(|node| (node.position, node.id)).collect();
        self.nodes = found;
    }

    /// The names in the order they'll have once `source` is moved to `target`,
    /// for a component to keep its own rather than get that of the place.
    pub fn order_after_move(&self, source: Range<usize>, target: usize) -> Vec<NodeId> {
        let (moved, rest): (Vec<_>, Vec<_>) =
            (self.nodes.iter()).partition(|node| source.contains(&node.position));
        let before = rest.iter().filter(|node| node.position < target).count();
        let (before, after) = rest.split_at(before);
        let order = before.iter().chain(&moved).chain(after);
        order.map(|node| node.id).collect()
    }

    pub fn assign(&mut self, order: &[NodeId]) {
        if order.len() != self.nodes.len() {
            return;
        }
        for (node, id) in self.nodes.iter_mut().zip(order) {
            node.id = *id;
        }
        self.by_position = (self.nodes.iter())
            .map(|node| (node.position, node.id))
            .collect();
    }

    pub fn at(&self, position: usize) -> Option<NodeId> {
        self.by_position.get(&position).copied()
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
        let mut names = NodeIds::default();
        names.update(&doc("<A />\n\n<A />\n\n<A />"));
        let first = ids(&names);
        // The first goes between the other two.
        let places: Vec<_> = names.by_position.keys().copied().collect();
        let order = names.order_after_move(places[0]..places[1], places[2]);
        names.assign(&order);
        assert_eq!(ids(&names), [first[1], first[0], first[2]]);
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
