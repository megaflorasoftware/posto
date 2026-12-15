//! Queries and copies on [`Node`], following ProseMirror's `Node` class.

use super::content::{compatible_content, ContentMatch};
use super::fragment::{self, slice_text, Fragment};
use super::resolved::ResolvedPos;
use super::{Attrs, Mark, MarkKind, Node, NodeKind};
use std::sync::Arc;

impl Node {
    /// A node of `kind` with attributes completed from the schema defaults.
    pub fn create(kind: NodeKind, attrs: &Attrs, content: Vec<Arc<Node>>) -> Node {
        Node::new(kind, kind.compute_attrs(attrs), content)
    }

    pub fn is_text(&self) -> bool {
        self.kind.is_text()
    }

    pub fn is_leaf(&self) -> bool {
        self.kind.is_leaf() || self.kind.is_text()
    }

    pub fn is_inline(&self) -> bool {
        self.kind.is_inline()
    }

    pub fn is_block(&self) -> bool {
        !self.kind.is_inline()
    }

    pub fn is_textblock(&self) -> bool {
        self.kind.is_textblock()
    }

    pub fn inline_content(&self) -> bool {
        self.kind.is_textblock()
    }

    pub fn is_atom(&self) -> bool {
        self.kind.is_leaf() || self.kind.is_text()
    }

    /// The text of a text node; empty for every other node.
    pub fn text_str(&self) -> &str {
        self.text.as_deref().unwrap_or("")
    }

    pub fn child_count(&self) -> usize {
        self.content.len()
    }

    pub fn child(&self, index: usize) -> &Arc<Node> {
        &self.content[index]
    }

    pub fn maybe_child(&self, index: usize) -> Option<&Arc<Node>> {
        self.content.get(index)
    }

    pub fn first_child(&self) -> Option<&Arc<Node>> {
        self.content.first()
    }

    pub fn last_child(&self) -> Option<&Arc<Node>> {
        self.content.last()
    }

    /// The same node with other content.
    pub fn copy(&self, content: Fragment) -> Node {
        Node {
            kind: self.kind,
            attrs: self.attrs.clone(),
            content,
            marks: self.marks.clone(),
            text: None,
            size_cache: Default::default(),
        }
    }

    pub fn with_marks(&self, marks: Vec<Mark>) -> Node {
        Node {
            marks,
            ..self.clone()
        }
    }

    pub fn with_text(&self, text: &str) -> Node {
        Node {
            text: Some(text.into()),
            ..self.clone()
        }
    }

    pub fn with_attrs(&self, attrs: Attrs) -> Node {
        Node {
            attrs,
            ..self.clone()
        }
    }

    /// Same type, attributes and marks.
    pub fn same_markup(&self, other: &Node) -> bool {
        self.kind == other.kind && self.attrs == other.attrs && self.marks == other.marks
    }

    pub fn has_markup(&self, kind: NodeKind, attrs: &Attrs, marks: &[Mark]) -> bool {
        self.kind == kind && self.attrs == *attrs && self.marks == marks
    }

    /// Structural equality that skips shared subtrees.
    pub fn eq_node(self: &Arc<Self>, other: &Arc<Node>) -> bool {
        Arc::ptr_eq(self, other) || {
            self.same_markup(other)
                && self.text == other.text
                && self.content.len() == other.content.len()
                && self
                    .content
                    .iter()
                    .zip(&other.content)
                    .all(|(a, b)| a.eq_node(b))
        }
    }

    /// Cuts out the part between two offsets in this node's content.
    pub fn cut(&self, from: usize, to: Option<usize>) -> Node {
        if self.is_text() {
            let text = self.text_str();
            let to = to.unwrap_or(text.len()).min(text.len());
            return self.with_text(slice_text(text, from, to));
        }
        let to = to.unwrap_or_else(|| self.content_size());
        if from == 0 && to == self.content_size() {
            return self.clone();
        }
        self.copy(fragment::cut(&self.content, from, to))
    }

    pub fn text_content(&self) -> String {
        if self.is_text() {
            return self.text_str().to_string();
        }
        let mut text = String::new();
        self.collect_text(&mut text);
        text
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.content {
            if child.is_text() {
                out.push_str(child.text_str());
            } else {
                child.collect_text(out);
            }
        }
    }

    pub fn text_between(
        &self,
        from: usize,
        to: usize,
        block_separator: Option<&str>,
        leaf_text: Option<&str>,
    ) -> String {
        fragment::text_between(&self.content, from, to, block_separator, leaf_text)
    }

    /// Calls `f(node, pos, parent, index)` for descendants overlapping
    /// `from..to` (content positions), descending while it returns true.
    pub fn nodes_between<F>(&self, from: usize, to: usize, mut f: F)
    where
        F: FnMut(&Arc<Node>, usize, Option<&Node>, usize) -> bool,
    {
        fragment::nodes_between(&self.content, from, to, 0, Some(self), &mut f);
    }

    pub fn descendants<F>(&self, f: F)
    where
        F: FnMut(&Arc<Node>, usize, Option<&Node>, usize) -> bool,
    {
        self.nodes_between(0, self.content_size(), f)
    }

    pub fn content_match_at(&self, index: usize) -> Option<ContentMatch> {
        ContentMatch::start(self.kind)
            .match_fragment(&self.content[..index.min(self.content.len())])
    }

    /// Whether replacing children `from..to` with `replacement[start..end]`
    /// leaves valid content.
    pub fn can_replace(&self, from: usize, to: usize, replacement: &[Arc<Node>]) -> bool {
        let Some(one) = self
            .content_match_at(from)
            .and_then(|matched| matched.match_fragment(replacement))
        else {
            return false;
        };
        let Some(two) = one.match_fragment(self.content.get(to..).unwrap_or(&[])) else {
            return false;
        };
        two.valid_end()
            && replacement
                .iter()
                .all(|child| self.kind.allows_marks(&child.marks))
    }

    pub fn can_replace_with(
        &self,
        from: usize,
        to: usize,
        kind: NodeKind,
        marks: Option<&[Mark]>,
    ) -> bool {
        if let Some(marks) = marks {
            if !self.kind.allows_marks(marks) {
                return false;
            }
        }
        self.content_match_at(from)
            .and_then(|matched| matched.match_type(kind))
            .and_then(|matched| matched.match_fragment(self.content.get(to..).unwrap_or(&[])))
            .is_some_and(|matched| matched.valid_end())
    }

    pub fn can_append(&self, other: &Node) -> bool {
        if !other.content.is_empty() {
            self.can_replace(self.child_count(), self.child_count(), &other.content)
        } else {
            compatible_content(self.kind, other.kind)
        }
    }

    pub fn resolve(
        self: &Arc<Self>,
        pos: usize,
    ) -> Result<ResolvedPos, crate::model::PositionError> {
        ResolvedPos::resolve(self, pos)
    }

    /// The node starting at `pos`, if any.
    pub fn node_at(&self, mut pos: usize) -> Option<&Arc<Node>> {
        let mut node = self;
        loop {
            let (index, offset) = fragment::find_index(&node.content, pos);
            let child = node.content.get(index)?;
            if offset == pos || child.is_text() {
                return Some(child);
            }
            pos -= offset + 1;
            node = child;
        }
    }

    /// The direct child after content offset `pos`, with its offset.
    pub fn child_after(&self, pos: usize) -> Option<(&Arc<Node>, usize, usize)> {
        let (index, offset) = fragment::find_index(&self.content, pos);
        self.content.get(index).map(|node| (node, index, offset))
    }

    pub fn child_before(&self, pos: usize) -> Option<(&Arc<Node>, usize, usize)> {
        if pos == 0 {
            return None;
        }
        let (index, offset) = fragment::find_index(&self.content, pos);
        if offset < pos {
            return self.content.get(index).map(|node| (node, index, offset));
        }
        let node = self.content.get(index.checked_sub(1)?)?;
        Some((node, index - 1, offset - node.node_size()))
    }

    pub fn range_has_mark(&self, from: usize, to: usize, kind: MarkKind) -> bool {
        let mut found = false;
        if to > from {
            self.nodes_between(from, to, |node, _, _, _| {
                if node.marks.iter().any(|mark| mark.kind == kind) {
                    found = true;
                }
                !found
            });
        }
        found
    }

    pub fn range_has_exact_mark(&self, from: usize, to: usize, mark: &Mark) -> bool {
        let mut found = false;
        if to > from {
            self.nodes_between(from, to, |node, _, _, _| {
                if mark.is_in_set(&node.marks) {
                    found = true;
                }
                !found
            });
        }
        found
    }

    /// Whether this node holds only empty paragraphs, TipTap's `isNodeEmpty`
    /// for the cases the editor uses.
    pub fn is_empty_textblock(&self) -> bool {
        self.is_textblock() && self.content.is_empty()
    }
}
