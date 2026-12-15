//! Selections, following prosemirror-state's `Selection` classes plus the
//! gap cursor from prosemirror-gapcursor. A selection is plain positions;
//! resolve them against the document when you need structure.

use crate::model::{Node, ResolvedPos, Slice};
use crate::transform::{doc_slice, Mappable};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SelectionKind {
    /// A caret or a text range; both ends point into textblocks.
    Text,
    /// One selectable node, from `anchor` to `head` (its end).
    Node,
    /// The whole document.
    All,
    /// A caret between two blocks where no text can go.
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Selection {
    pub kind: SelectionKind,
    pub anchor: usize,
    pub head: usize,
}

/// A selection reduced to what survives mapping, for history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bookmark {
    Text { anchor: usize, head: usize },
    Node { anchor: usize },
    All,
    Gap { pos: usize },
}

impl Selection {
    /// A text selection, without checks. Prefer [`Selection::text`].
    pub fn text_unchecked(anchor: usize, head: usize) -> Selection {
        Selection {
            kind: SelectionKind::Text,
            anchor,
            head,
        }
    }

    pub fn cursor(pos: usize) -> Selection {
        Selection::text_unchecked(pos, pos)
    }

    /// A text selection with both ends clamped to valid positions.
    pub fn text(doc: &Arc<Node>, anchor: usize, head: usize) -> Selection {
        let anchor = crate::model::text::clamp_position(doc, anchor);
        let head = crate::model::text::clamp_position(doc, head);
        Selection::text_unchecked(anchor, head)
    }

    /// Selects the node starting at `pos`, if there is one.
    pub fn node(doc: &Arc<Node>, pos: usize) -> Option<Selection> {
        let resolved = doc.resolve(pos).ok()?;
        let node = resolved.node_after()?;
        Some(Selection {
            kind: SelectionKind::Node,
            anchor: pos,
            head: pos + node.node_size(),
        })
    }

    pub fn all(doc: &Arc<Node>) -> Selection {
        Selection {
            kind: SelectionKind::All,
            anchor: 0,
            head: doc.content_size(),
        }
    }

    pub fn gap(pos: usize) -> Selection {
        Selection {
            kind: SelectionKind::Gap,
            anchor: pos,
            head: pos,
        }
    }

    pub fn from(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn to(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn is_text(&self) -> bool {
        self.kind == SelectionKind::Text
    }

    pub fn is_node(&self) -> bool {
        self.kind == SelectionKind::Node
    }

    pub fn is_all(&self) -> bool {
        self.kind == SelectionKind::All
    }

    pub fn is_gap(&self) -> bool {
        self.kind == SelectionKind::Gap
    }

    /// The caret position of an empty text selection, ProseMirror's
    /// `$cursor`.
    pub fn cursor_pos(&self) -> Option<usize> {
        (self.kind == SelectionKind::Text && self.anchor == self.head).then_some(self.head)
    }

    /// Whether the view should draw a caret or text highlight; node
    /// selections and gap cursors draw differently.
    pub fn visible(&self) -> bool {
        matches!(self.kind, SelectionKind::Text | SelectionKind::All)
    }

    pub fn resolve_from(&self, doc: &Arc<Node>) -> Option<ResolvedPos> {
        doc.resolve(self.from()).ok()
    }

    pub fn resolve_to(&self, doc: &Arc<Node>) -> Option<ResolvedPos> {
        doc.resolve(self.to()).ok()
    }

    pub fn resolve_anchor(&self, doc: &Arc<Node>) -> Option<ResolvedPos> {
        doc.resolve(self.anchor).ok()
    }

    pub fn resolve_head(&self, doc: &Arc<Node>) -> Option<ResolvedPos> {
        doc.resolve(self.head).ok()
    }

    /// The selected node of a node selection.
    pub fn selected_node(&self, doc: &Arc<Node>) -> Option<Arc<Node>> {
        if self.kind != SelectionKind::Node {
            return None;
        }
        doc.node_at(self.anchor).cloned()
    }

    /// The selected content, open on both sides as far as the endpoints go.
    pub fn content(&self, doc: &Arc<Node>) -> Slice {
        match self.kind {
            SelectionKind::Node => match doc.node_at(self.anchor) {
                Some(node) => Slice::new(vec![node.clone()], 0, 0),
                None => Slice::empty(),
            },
            SelectionKind::Gap => Slice::empty(),
            _ => content_with_parents(doc, self.from(), self.to()),
        }
    }

    /// Maps the selection through changes into `doc`.
    pub fn map(&self, doc: &Arc<Node>, mapping: &dyn Mappable) -> Selection {
        match self.kind {
            SelectionKind::Text => {
                let head = mapping.map_pos(self.head, 1);
                let Ok(resolved_head) = doc.resolve(head) else {
                    return Selection::at_start(doc);
                };
                if !resolved_head.parent().inline_content() {
                    return Selection::near(&resolved_head, 1);
                }
                let anchor = mapping.map_pos(self.anchor, 1);
                let anchor_ok = doc
                    .resolve(anchor)
                    .is_ok_and(|r| r.parent().inline_content());
                Selection::text_unchecked(if anchor_ok { anchor } else { head }, head)
            }
            SelectionKind::Node => {
                let result = mapping.map_pos_result(self.anchor, 1);
                let Ok(resolved) = doc.resolve(result.pos) else {
                    return Selection::at_start(doc);
                };
                if result.deleted() {
                    return Selection::near(&resolved, 1);
                }
                Selection::node(doc, result.pos).unwrap_or_else(|| Selection::near(&resolved, 1))
            }
            SelectionKind::All => Selection::all(doc),
            SelectionKind::Gap => {
                let pos = mapping.map_pos(self.head, 1);
                match doc.resolve(pos) {
                    Ok(resolved) if gap_valid(&resolved) => Selection::gap(pos),
                    Ok(resolved) => Selection::near(&resolved, 1),
                    Err(_) => Selection::at_start(doc),
                }
            }
        }
    }

    pub fn bookmark(&self) -> Bookmark {
        match self.kind {
            SelectionKind::Text => Bookmark::Text {
                anchor: self.anchor,
                head: self.head,
            },
            SelectionKind::Node => Bookmark::Node {
                anchor: self.anchor,
            },
            SelectionKind::All => Bookmark::All,
            SelectionKind::Gap => Bookmark::Gap { pos: self.anchor },
        }
    }

    /// A text selection between two positions, moving ends that aren't in
    /// textblocks to the nearest place that is.
    pub fn between(
        doc: &Arc<Node>,
        anchor: &ResolvedPos,
        head: &ResolvedPos,
        bias: Option<isize>,
    ) -> Selection {
        let d_pos = anchor.pos as isize - head.pos as isize;
        let mut bias = bias.unwrap_or(0);
        if bias == 0 || d_pos != 0 {
            bias = if d_pos >= 0 { 1 } else { -1 };
        }
        let mut head_pos = head.clone();
        if !head.parent().inline_content() {
            let found = Selection::find_from(head, bias, true)
                .or_else(|| Selection::find_from(head, -bias, true));
            match found {
                Some(found) => match doc.resolve(found.head) {
                    Ok(resolved) => head_pos = resolved,
                    Err(_) => return Selection::near(head, bias),
                },
                None => return Selection::near(head, bias),
            }
        }
        let mut anchor_pos = anchor.clone();
        if !anchor.parent().inline_content() {
            if d_pos == 0 {
                anchor_pos = head_pos.clone();
            } else {
                let found = Selection::find_from(anchor, -bias, true)
                    .or_else(|| Selection::find_from(anchor, bias, true));
                if let Some(found) = found {
                    if let Ok(resolved) = doc.resolve(found.anchor) {
                        anchor_pos = resolved;
                    }
                }
                if (anchor_pos.pos < head_pos.pos) != (d_pos < 0) {
                    anchor_pos = head_pos.clone();
                }
            }
        }
        Selection::text_unchecked(anchor_pos.pos, head_pos.pos)
    }

    /// The first valid selection starting at `pos` going in `dir`.
    pub fn find_from(pos: &ResolvedPos, dir: isize, text_only: bool) -> Option<Selection> {
        let doc = pos.doc();
        if pos.parent().inline_content() {
            return Some(Selection::cursor(pos.pos));
        }
        if let Some(found) = find_selection_in(
            doc,
            pos.parent(),
            pos.pos,
            pos.index(pos.depth()),
            dir,
            text_only,
        ) {
            return Some(found);
        }
        for depth in (0..pos.depth()).rev() {
            let found = if dir < 0 {
                find_selection_in(
                    doc,
                    pos.node(depth),
                    pos.before(depth + 1),
                    pos.index(depth),
                    dir,
                    text_only,
                )
            } else {
                find_selection_in(
                    doc,
                    pos.node(depth),
                    pos.after(depth + 1),
                    pos.index(depth) + 1,
                    dir,
                    text_only,
                )
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// The selection nearest `pos`, looking first in direction `bias`.
    pub fn near(pos: &ResolvedPos, bias: isize) -> Selection {
        Selection::find_from(pos, bias, false)
            .or_else(|| Selection::find_from(pos, -bias, false))
            .unwrap_or_else(|| Selection::all(pos.doc()))
    }

    pub fn at_start(doc: &Arc<Node>) -> Selection {
        find_selection_in(doc, doc, 0, 0, 1, false).unwrap_or_else(|| Selection::all(doc))
    }

    pub fn at_end(doc: &Arc<Node>) -> Selection {
        find_selection_in(doc, doc, doc.content_size(), doc.child_count(), -1, false)
            .unwrap_or_else(|| Selection::all(doc))
    }

    /// Whether a node can be selected as a node selection.
    pub fn is_selectable(node: &Node) -> bool {
        node.kind.is_selectable()
    }

    /// Checks the selection against `doc`: positions in range and not inside
    /// characters, text ends in textblocks (or at least valid), node
    /// selections on a selectable node.
    pub fn is_valid(&self, doc: &Arc<Node>) -> bool {
        let (Ok(anchor), Ok(_head)) = (doc.resolve(self.anchor), doc.resolve(self.head)) else {
            return false;
        };
        match self.kind {
            SelectionKind::Text => true,
            SelectionKind::Node => anchor
                .node_after()
                .is_some_and(|node| self.head == self.anchor + node.node_size()),
            SelectionKind::All => self.anchor == 0 && self.head == doc.content_size(),
            SelectionKind::Gap => self.anchor == self.head,
        }
    }
}

impl Bookmark {
    pub fn map(&self, mapping: &dyn Mappable) -> Bookmark {
        match *self {
            Bookmark::Text { anchor, head } => Bookmark::Text {
                anchor: mapping.map_pos(anchor, 1),
                head: mapping.map_pos(head, 1),
            },
            Bookmark::Node { anchor } => {
                let result = mapping.map_pos_result(anchor, 1);
                if result.deleted() {
                    Bookmark::Text {
                        anchor: result.pos,
                        head: result.pos,
                    }
                } else {
                    Bookmark::Node { anchor: result.pos }
                }
            }
            Bookmark::All => Bookmark::All,
            Bookmark::Gap { pos } => Bookmark::Gap {
                pos: mapping.map_pos(pos, 1),
            },
        }
    }

    pub fn resolve(&self, doc: &Arc<Node>) -> Selection {
        let clamp = |pos: usize| crate::model::text::clamp_position(doc, pos);
        match *self {
            Bookmark::Text { anchor, head } => {
                let (Ok(anchor), Ok(head)) = (doc.resolve(clamp(anchor)), doc.resolve(clamp(head)))
                else {
                    return Selection::at_start(doc);
                };
                Selection::between(doc, &anchor, &head, None)
            }
            Bookmark::Node { anchor } => {
                let Ok(resolved) = doc.resolve(clamp(anchor)) else {
                    return Selection::at_start(doc);
                };
                match resolved.node_after() {
                    Some(node) if node.kind.is_selectable() => Selection::node(doc, resolved.pos)
                        .unwrap_or_else(|| Selection::near(&resolved, 1)),
                    _ => Selection::near(&resolved, 1),
                }
            }
            Bookmark::All => Selection::all(doc),
            Bookmark::Gap { pos } => {
                let Ok(resolved) = doc.resolve(clamp(pos)) else {
                    return Selection::at_start(doc);
                };
                if gap_valid(&resolved) {
                    Selection::gap(resolved.pos)
                } else {
                    Selection::near(&resolved, 1)
                }
            }
        }
    }
}

/// `doc.slice(from, to, true)`: the content with all its ancestors open.
fn content_with_parents(doc: &Arc<Node>, from: usize, to: usize) -> Slice {
    if from == to {
        return Slice::empty();
    }
    let (Ok(start), Ok(end)) = (doc.resolve(from), doc.resolve(to)) else {
        return Slice::empty();
    };
    let content = crate::model::fragment::cut(&doc.content, start.pos, end.pos);
    Slice::new(content, start.depth(), end.depth())
}

pub(crate) fn find_selection_in(
    doc: &Arc<Node>,
    node: &Node,
    pos: usize,
    index: usize,
    dir: isize,
    text_only: bool,
) -> Option<Selection> {
    if node.inline_content() {
        return Some(Selection::cursor(pos));
    }
    let mut pos = pos as isize;
    let mut i = index as isize - if dir > 0 { 0 } else { 1 };
    while if dir > 0 {
        i < node.child_count() as isize
    } else {
        i >= 0
    } {
        let child = &node.content[i as usize];
        if !child.is_atom() {
            let start = if dir < 0 { child.child_count() } else { 0 };
            if let Some(inner) =
                find_selection_in(doc, child, (pos + dir) as usize, start, dir, text_only)
            {
                return Some(inner);
            }
        } else if !text_only && child.kind.is_selectable() {
            let at = pos
                - if dir < 0 {
                    child.node_size() as isize
                } else {
                    0
                };
            return Selection::node(doc, at as usize);
        }
        pos += child.node_size() as isize * dir;
        i += dir;
    }
    None
}

fn needs_gap(node: &Node) -> bool {
    node.is_atom() || node.kind.is_isolating()
}

fn closed_before(pos: &ResolvedPos) -> bool {
    for depth in (0..=pos.depth()).rev() {
        let index = pos.index(depth);
        let parent = pos.node(depth);
        if index == 0 {
            if parent.kind.is_isolating() {
                return true;
            }
            continue;
        }
        let mut before = parent.content[index - 1].clone();
        loop {
            if (before.child_count() == 0 && !before.inline_content()) || needs_gap(&before) {
                return true;
            }
            if before.inline_content() {
                return false;
            }
            match before.last_child() {
                Some(last) => before = last.clone(),
                None => return true,
            }
        }
    }
    true
}

fn closed_after(pos: &ResolvedPos) -> bool {
    for depth in (0..=pos.depth()).rev() {
        let index = pos.index_after(depth);
        let parent = pos.node(depth);
        if index == parent.child_count() {
            if parent.kind.is_isolating() {
                return true;
            }
            continue;
        }
        let mut after = parent.content[index].clone();
        loop {
            if (after.child_count() == 0 && !after.inline_content()) || needs_gap(&after) {
                return true;
            }
            if after.inline_content() {
                return false;
            }
            match after.first_child() {
                Some(first) => after = first.clone(),
                None => return true,
            }
        }
    }
    true
}

/// Whether a gap cursor may sit at `pos`, prosemirror-gapcursor's `valid`.
pub fn gap_valid(pos: &ResolvedPos) -> bool {
    let parent = pos.parent();
    if parent.inline_content() || !closed_before(pos) || !closed_after(pos) {
        return false;
    }
    parent
        .content_match_at(pos.index(pos.depth()))
        .and_then(|m| m.default_type())
        .is_some_and(|kind| kind.is_textblock())
}

/// The next gap cursor position from `pos` in `dir`,
/// `GapCursor.findGapCursorFrom`.
pub fn find_gap_cursor_from(pos: &ResolvedPos, dir: isize, must_move: bool) -> Option<ResolvedPos> {
    let doc = pos.doc().clone();
    let mut current = pos.clone();
    let mut must_move = must_move;
    'search: loop {
        if !must_move && gap_valid(&current) {
            return Some(current);
        }
        let mut p = current.pos as isize;
        let next: Option<Arc<Node>>;
        let mut depth = current.depth();
        loop {
            let parent = current.node(depth);
            let has_next = if dir > 0 {
                current.index_after(depth) < parent.child_count()
            } else {
                current.index(depth) > 0
            };
            if has_next {
                let index = if dir > 0 {
                    current.index_after(depth)
                } else {
                    current.index(depth) - 1
                };
                next = Some(parent.content[index].clone());
                break;
            } else if depth == 0 {
                return None;
            }
            p += dir;
            let resolved = doc.resolve(p as usize).ok()?;
            if gap_valid(&resolved) {
                return Some(resolved);
            }
            depth -= 1;
        }
        let mut next = next?;
        loop {
            let inside = if dir > 0 {
                next.first_child().cloned()
            } else {
                next.last_child().cloned()
            };
            let Some(inside) = inside else {
                if next.is_atom() && !next.is_text() && !next.kind.is_selectable() {
                    current = doc
                        .resolve((p + next.node_size() as isize * dir) as usize)
                        .ok()?;
                    must_move = false;
                    continue 'search;
                }
                break;
            };
            next = inside;
            p += dir;
            let resolved = doc.resolve(p as usize).ok()?;
            if gap_valid(&resolved) {
                return Some(resolved);
            }
        }
        return None;
    }
}

impl Selection {
    pub fn slice_between(doc: &Arc<Node>, from: usize, to: usize) -> Slice {
        doc_slice(doc, from, to).unwrap_or_default()
    }
}
