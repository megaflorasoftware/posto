//! Resolved positions, ProseMirror's `ResolvedPos`: a position with the
//! path of ancestors leading to it.

use super::fragment::find_index;
use super::{Mark, Node};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PositionError {
    OutOfRange {
        pos: usize,
        size: usize,
    },
    /// The position falls between the bytes of one UTF-8 character.
    InsideCharacter {
        pos: usize,
    },
}

impl std::fmt::Display for PositionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfRange { pos, size } => write!(f, "position {pos} out of range 0..={size}"),
            Self::InsideCharacter { pos } => write!(f, "position {pos} is inside a character"),
        }
    }
}

impl std::error::Error for PositionError {}

#[derive(Clone, Debug)]
struct Level {
    node: Arc<Node>,
    index: usize,
    /// Absolute position where the child at `index` starts.
    offset: usize,
}

#[derive(Clone, Debug)]
pub struct ResolvedPos {
    pub pos: usize,
    path: Vec<Level>,
    pub parent_offset: usize,
}

impl ResolvedPos {
    pub fn resolve(doc: &Arc<Node>, pos: usize) -> Result<ResolvedPos, PositionError> {
        let size = doc.content_size();
        if pos > size {
            return Err(PositionError::OutOfRange { pos, size });
        }
        let mut path = Vec::new();
        let mut start = 0;
        let mut parent_offset = pos;
        let mut node = doc.clone();
        loop {
            let (index, offset) = find_index(&node.content, parent_offset);
            let rem = parent_offset - offset;
            path.push(Level {
                node: node.clone(),
                index,
                offset: start + offset,
            });
            if rem == 0 {
                break;
            }
            let child = node.content[index].clone();
            if child.is_text() {
                if !child.text_str().is_char_boundary(rem) {
                    return Err(PositionError::InsideCharacter { pos });
                }
                break;
            }
            parent_offset = rem - 1;
            start += offset + 1;
            node = child;
        }
        Ok(ResolvedPos {
            pos,
            path,
            parent_offset,
        })
    }

    pub fn depth(&self) -> usize {
        self.path.len() - 1
    }

    pub fn parent(&self) -> &Arc<Node> {
        &self.path[self.depth()].node
    }

    pub fn doc(&self) -> &Arc<Node> {
        &self.path[0].node
    }

    pub fn node(&self, depth: usize) -> &Arc<Node> {
        &self.path[depth].node
    }

    pub fn index(&self, depth: usize) -> usize {
        self.path[depth].index
    }

    pub fn index_after(&self, depth: usize) -> usize {
        self.index(depth) + usize::from(!(depth == self.depth() && self.text_offset() == 0))
    }

    pub fn start(&self, depth: usize) -> usize {
        if depth == 0 {
            0
        } else {
            self.path[depth - 1].offset + 1
        }
    }

    pub fn end(&self, depth: usize) -> usize {
        self.start(depth) + self.node(depth).content_size()
    }

    /// The position before the ancestor at `depth`, which must be at least 1.
    pub fn before(&self, depth: usize) -> usize {
        debug_assert!(depth > 0, "no position before the top-level node");
        if depth == self.depth() + 1 {
            self.pos
        } else {
            self.path[depth.max(1) - 1].offset
        }
    }

    pub fn after(&self, depth: usize) -> usize {
        debug_assert!(depth > 0, "no position after the top-level node");
        if depth == self.depth() + 1 {
            self.pos
        } else {
            let depth = depth.max(1);
            self.path[depth - 1].offset + self.path[depth].node.node_size()
        }
    }

    pub fn text_offset(&self) -> usize {
        self.pos - self.path[self.depth()].offset
    }

    pub fn node_after(&self) -> Option<Arc<Node>> {
        let parent = self.parent();
        let index = self.index(self.depth());
        let child = parent.content.get(index)?;
        let offset = self.text_offset();
        if offset > 0 {
            Some(Arc::new(child.cut(offset, None)))
        } else {
            Some(child.clone())
        }
    }

    pub fn node_before(&self) -> Option<Arc<Node>> {
        let parent = self.parent();
        let index = self.index(self.depth());
        let offset = self.text_offset();
        if offset > 0 {
            return Some(Arc::new(parent.content[index].cut(0, Some(offset))));
        }
        if index == 0 {
            None
        } else {
            Some(parent.content[index - 1].clone())
        }
    }

    pub fn pos_at_index(&self, index: usize, depth: usize) -> usize {
        let node = self.node(depth);
        let mut pos = self.start(depth);
        for child in node.content.iter().take(index) {
            pos += child.node_size();
        }
        pos
    }

    /// The marks typed text gets here.
    pub fn marks(&self) -> Vec<Mark> {
        let parent = self.parent();
        let index = self.index(self.depth());
        if parent.content.is_empty() {
            return Vec::new();
        }
        if self.text_offset() > 0 {
            return parent.content[index].marks.clone();
        }
        let mut main = index.checked_sub(1).and_then(|i| parent.content.get(i));
        let mut other = parent.content.get(index);
        if main.is_none() {
            std::mem::swap(&mut main, &mut other);
        }
        let Some(main) = main else {
            return Vec::new();
        };
        let mut marks = main.marks.clone();
        marks.retain(|mark| {
            mark.kind.inclusive() || other.is_some_and(|other| mark.is_in_set(&other.marks))
        });
        marks
    }

    pub fn marks_across(&self, end: &ResolvedPos) -> Option<Vec<Mark>> {
        let after = self.parent().content.get(self.index(self.depth()))?;
        if !after.is_inline() {
            return None;
        }
        let next = end.parent().content.get(end.index(end.depth()));
        let mut marks = after.marks.clone();
        marks.retain(|mark| {
            mark.kind.inclusive() || next.is_some_and(|next| mark.is_in_set(&next.marks))
        });
        Some(marks)
    }

    pub fn shared_depth(&self, pos: usize) -> usize {
        for depth in (1..=self.depth()).rev() {
            if self.start(depth) <= pos && self.end(depth) >= pos {
                return depth;
            }
        }
        0
    }

    pub fn block_range(&self, other: &ResolvedPos) -> Option<NodeRange> {
        self.block_range_where(other, |_| true)
    }

    pub fn block_range_where(
        &self,
        other: &ResolvedPos,
        pred: impl Fn(&Node) -> bool,
    ) -> Option<NodeRange> {
        if other.pos < self.pos {
            return other.block_range_where(self, pred);
        }
        let skip = usize::from(self.parent().inline_content() || self.pos == other.pos);
        let top = self.depth() as isize - skip as isize;
        let mut depth = top;
        while depth >= 0 {
            let d = depth as usize;
            if other.pos <= self.end(d) && pred(self.node(d)) {
                return Some(NodeRange {
                    from: self.clone(),
                    to: other.clone(),
                    depth: d,
                });
            }
            depth -= 1;
        }
        None
    }

    pub fn same_parent(&self, other: &ResolvedPos) -> bool {
        self.pos - self.parent_offset == other.pos - other.parent_offset
    }

    pub fn min<'a>(&'a self, other: &'a ResolvedPos) -> &'a ResolvedPos {
        if other.pos < self.pos {
            other
        } else {
            self
        }
    }

    pub fn max<'a>(&'a self, other: &'a ResolvedPos) -> &'a ResolvedPos {
        if other.pos > self.pos {
            other
        } else {
            self
        }
    }
}

/// A flat range of siblings, ProseMirror's `NodeRange`.
#[derive(Clone, Debug)]
pub struct NodeRange {
    pub from: ResolvedPos,
    pub to: ResolvedPos,
    pub depth: usize,
}

impl NodeRange {
    pub fn start(&self) -> usize {
        self.from.before(self.depth + 1)
    }

    pub fn end(&self) -> usize {
        self.to.after(self.depth + 1)
    }

    pub fn parent(&self) -> &Arc<Node> {
        self.from.node(self.depth)
    }

    pub fn start_index(&self) -> usize {
        self.from.index(self.depth)
    }

    pub fn end_index(&self) -> usize {
        self.to.index_after(self.depth)
    }
}
