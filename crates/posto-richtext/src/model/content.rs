//! Content matching, ProseMirror's `ContentMatch`. A match is a state while
//! reading a node's children left to right: which term of the content
//! expression comes next and whether the current term has met its minimum.

use super::schema::Term;
use super::{Attrs, Node, NodeKind};
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContentMatch {
    kind: NodeKind,
    term: u8,
    /// How many nodes the current term has taken, saturated at one: a
    /// repeating term behaves the same after one node as after many.
    taken: u8,
}

impl ContentMatch {
    /// The match at the start of `kind`'s content.
    pub fn start(kind: NodeKind) -> ContentMatch {
        ContentMatch {
            kind,
            term: 0,
            taken: 0,
        }
    }

    fn terms(self) -> &'static [Term] {
        self.kind.terms()
    }

    pub fn match_type(self, kind: NodeKind) -> Option<ContentMatch> {
        let terms = self.terms();
        let mut index = self.term as usize;
        let mut taken = self.taken;
        while let Some(term) = terms.get(index) {
            if term.types.contains(kind) && (term.repeat || taken == 0) {
                return Some(ContentMatch {
                    kind: self.kind,
                    term: index as u8,
                    taken: 1,
                });
            }
            if taken < term.min {
                return None;
            }
            index += 1;
            taken = 0;
        }
        None
    }

    pub fn match_fragment(self, content: &[Arc<Node>]) -> Option<ContentMatch> {
        let mut current = self;
        for child in content {
            current = current.match_type(child.kind)?;
        }
        Some(current)
    }

    pub fn valid_end(self) -> bool {
        let terms = self.terms();
        let index = self.term as usize;
        match terms.get(index) {
            None => true,
            Some(term) => {
                self.taken >= term.min && terms[index + 1..].iter().all(|term| term.min == 0)
            }
        }
    }

    /// The outgoing edges in the order ProseMirror's DFA lists them.
    pub fn edges(self) -> Vec<(NodeKind, ContentMatch)> {
        let terms = self.terms();
        let mut edges: Vec<(NodeKind, ContentMatch)> = Vec::new();
        let mut index = self.term as usize;
        let mut taken = self.taken;
        while let Some(term) = terms.get(index) {
            if term.repeat || taken == 0 {
                for kind in term.types.iter() {
                    if !edges.iter().any(|(seen, _)| *seen == kind) {
                        let next = ContentMatch {
                            kind: self.kind,
                            term: index as u8,
                            taken: 1,
                        };
                        edges.push((kind, next));
                    }
                }
            }
            if taken < term.min {
                break;
            }
            index += 1;
            taken = 0;
        }
        edges
    }

    pub fn inline_content(self) -> bool {
        self.edges()
            .first()
            .is_some_and(|(kind, _)| kind.is_inline())
    }

    /// The first type that could go here and can be created empty.
    pub fn default_type(self) -> Option<NodeKind> {
        self.edges()
            .into_iter()
            .map(|(kind, _)| kind)
            .find(|kind| !kind.is_text())
    }

    pub fn compatible(self, other: ContentMatch) -> bool {
        let mine = self.edges();
        let theirs = other.edges();
        mine.iter()
            .any(|(kind, _)| theirs.iter().any(|(other, _)| other == kind))
    }

    /// Nodes that, inserted here, let `after[start_index..]` follow (and,
    /// with `to_end`, end the content validly). Depth-first like ProseMirror.
    pub fn fill_before(
        self,
        after: &[Arc<Node>],
        to_end: bool,
        start_index: usize,
    ) -> Option<Vec<Arc<Node>>> {
        let mut seen = vec![self];
        let mut types = Vec::new();
        if self.search_fill(after, to_end, start_index, &mut seen, &mut types) {
            types
                .into_iter()
                .map(|kind| create_and_fill(kind, &Attrs::new(), Vec::new()))
                .collect()
        } else {
            None
        }
    }

    fn search_fill(
        self,
        after: &[Arc<Node>],
        to_end: bool,
        start_index: usize,
        seen: &mut Vec<ContentMatch>,
        types: &mut Vec<NodeKind>,
    ) -> bool {
        let finished = self.match_fragment(after.get(start_index..).unwrap_or(&[]));
        if let Some(finished) = finished {
            if !to_end || finished.valid_end() {
                return true;
            }
        }
        for (kind, next) in self.edges() {
            if !kind.is_text() && !seen.contains(&next) {
                seen.push(next);
                types.push(kind);
                if next.search_fill(after, to_end, start_index, seen, types) {
                    return true;
                }
                types.pop();
            }
        }
        false
    }

    /// Wrapper kinds (outermost first) that would let `target` appear here.
    pub fn find_wrapping(self, target: NodeKind) -> Option<Vec<NodeKind>> {
        struct Active {
            matched: ContentMatch,
            kind: Option<NodeKind>,
            via: Option<usize>,
        }
        let mut seen: Vec<NodeKind> = Vec::new();
        let mut nodes = vec![Active {
            matched: self,
            kind: None,
            via: None,
        }];
        let mut queue = VecDeque::from([0usize]);
        while let Some(current) = queue.pop_front() {
            let matched = nodes[current].matched;
            if matched.match_type(target).is_some() {
                let mut result = Vec::new();
                let mut at = Some(current);
                while let Some(index) = at {
                    if let Some(kind) = nodes[index].kind {
                        result.push(kind);
                    }
                    at = nodes[index].via;
                }
                result.reverse();
                return Some(result);
            }
            for (kind, next) in matched.edges() {
                if !kind.is_leaf()
                    && !kind.is_text()
                    && !seen.contains(&kind)
                    && (nodes[current].kind.is_none() || next.valid_end())
                {
                    seen.push(kind);
                    nodes.push(Active {
                        matched: ContentMatch::start(kind),
                        kind: Some(kind),
                        via: Some(current),
                    });
                    queue.push_back(nodes.len() - 1);
                }
            }
        }
        None
    }
}

pub fn valid_content(kind: NodeKind, content: &[Arc<Node>]) -> bool {
    if kind.is_leaf() || kind.is_text() {
        return content.is_empty();
    }
    ContentMatch::start(kind)
        .match_fragment(content)
        .is_some_and(|matched| matched.valid_end())
}

/// Whether `a` and `b` can join content, ProseMirror's `compatibleContent`.
pub fn compatible_content(a: NodeKind, b: NodeKind) -> bool {
    a == b || ContentMatch::start(a).compatible(ContentMatch::start(b))
}

/// Creates a node of `kind`, adding whatever content it needs before and
/// after `content` to be valid. ProseMirror's `createAndFill`.
pub fn create_and_fill(
    kind: NodeKind,
    attrs: &Attrs,
    content: Vec<Arc<Node>>,
) -> Option<Arc<Node>> {
    let start = ContentMatch::start(kind);
    let mut content = content;
    if !content.is_empty() {
        let before = start.fill_before(&content, false, 0)?;
        if !before.is_empty() {
            let mut joined = before;
            joined.extend(content);
            content = joined;
        }
    }
    let matched = start.match_fragment(&content)?;
    let after = matched.fill_before(&[], true, 0)?;
    content.extend(after);
    if !valid_content(kind, &content) {
        return None;
    }
    Some(Arc::new(Node::new(
        kind,
        kind.compute_attrs(attrs),
        content,
    )))
}
