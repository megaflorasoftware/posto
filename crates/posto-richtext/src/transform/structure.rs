//! Structural helpers, a port of prosemirror-transform's `structure.ts`:
//! lifting, wrapping, block type changes, splitting and joining.

use super::mark::clear_incompatible;
use super::step::{Step, StepError};
use super::{Transform, TransformError};
use crate::model::content::{compatible_content, ContentMatch};
use crate::model::{fragment, Attrs, Fragment, Mark, Node, NodeKind, NodeRange, Slice};
use std::sync::Arc;

/// A wrapper node type and its attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Wrapper {
    pub kind: NodeKind,
    pub attrs: Attrs,
}

impl Wrapper {
    pub fn new(kind: NodeKind) -> Wrapper {
        Wrapper {
            kind,
            attrs: Attrs::new(),
        }
    }

    pub fn with_attrs(kind: NodeKind, attrs: Attrs) -> Wrapper {
        Wrapper { kind, attrs }
    }
}

fn cut_by_index(content: &[Arc<Node>], from: usize, to: usize) -> Fragment {
    content
        .get(from..to.min(content.len()))
        .unwrap_or(&[])
        .to_vec()
}

fn can_cut(node: &Node, start: usize, end: usize) -> bool {
    (start == 0 || node.can_replace(start, node.child_count(), &[]))
        && (end == node.child_count() || node.can_replace(0, end, &[]))
}

/// The depth the range could be lifted to, if any.
pub fn lift_target(range: &NodeRange) -> Option<usize> {
    let parent = range.parent();
    let content = cut_by_index(&parent.content, range.start_index(), range.end_index());
    let mut content_before = 0;
    let mut content_after = 0;
    let mut depth = range.depth;
    loop {
        let node = range.from.node(depth);
        let index = range.from.index(depth) + content_before;
        let end_index = range.to.index_after(depth) - content_after;
        if depth < range.depth && node.can_replace(index, end_index, &content) {
            return Some(depth);
        }
        if depth == 0 || node.kind.is_isolating() || !can_cut(node, index, end_index) {
            break;
        }
        if index > 0 {
            content_before = 1;
        }
        if end_index < node.child_count() {
            content_after = 1;
        }
        depth -= 1;
    }
    None
}

pub(super) fn lift(
    tr: &mut Transform,
    range: &NodeRange,
    target: usize,
) -> Result<(), TransformError> {
    let (from, to, depth) = (&range.from, &range.to, range.depth);
    let gap_start = from.before(depth + 1);
    let gap_end = to.after(depth + 1);
    let mut start = gap_start;
    let mut end = gap_end;
    let mut before: Fragment = Vec::new();
    let mut open_start = 0;
    let mut splitting = false;
    for d in (target + 1..=depth).rev() {
        if splitting || from.index(d) > 0 {
            splitting = true;
            before = vec![Arc::new(from.node(d).copy(before))];
            open_start += 1;
        } else {
            start -= 1;
        }
    }
    let mut after: Fragment = Vec::new();
    let mut open_end = 0;
    let mut splitting = false;
    for d in (target + 1..=depth).rev() {
        if splitting || to.after(d + 1) < to.end(d) {
            splitting = true;
            after = vec![Arc::new(to.node(d).copy(after))];
            open_end += 1;
        } else {
            end += 1;
        }
    }
    let insert = fragment::size(&before) - open_start;
    tr.step(Step::ReplaceAround {
        from: start,
        to: end,
        gap_from: gap_start,
        gap_to: gap_end,
        slice: Slice::new(fragment::append(&before, &after), open_start, open_end),
        insert,
        structure: true,
    })?;
    Ok(())
}

/// Wrappers that would wrap `range` in `kind`, including any needed around
/// it and inside it.
pub fn find_wrapping(range: &NodeRange, kind: NodeKind, attrs: &Attrs) -> Option<Vec<Wrapper>> {
    find_wrapping_with_inner(range, kind, attrs, range)
}

/// [`find_wrapping`] where the content to fit inside the wrapper is
/// `inner_range` rather than `range` (list wrapping joins into the list
/// above, so the two differ).
pub fn find_wrapping_with_inner(
    range: &NodeRange,
    kind: NodeKind,
    attrs: &Attrs,
    inner_range: &NodeRange,
) -> Option<Vec<Wrapper>> {
    let around = find_wrapping_outside(range, kind)?;
    let inner = find_wrapping_inside(inner_range, kind)?;
    let mut result: Vec<Wrapper> = around.into_iter().map(Wrapper::new).collect();
    result.push(Wrapper::with_attrs(kind, attrs.clone()));
    result.extend(inner.into_iter().map(Wrapper::new));
    Some(result)
}

fn find_wrapping_outside(range: &NodeRange, kind: NodeKind) -> Option<Vec<NodeKind>> {
    let parent = range.parent();
    let around = parent
        .content_match_at(range.start_index())?
        .find_wrapping(kind)?;
    let outer = around.first().copied().unwrap_or(kind);
    parent
        .can_replace_with(range.start_index(), range.end_index(), outer, None)
        .then_some(around)
}

fn find_wrapping_inside(range: &NodeRange, kind: NodeKind) -> Option<Vec<NodeKind>> {
    let parent = range.parent();
    let inner = parent.content.get(range.start_index())?;
    let inside = ContentMatch::start(kind).find_wrapping(inner.kind)?;
    let last = inside.last().copied().unwrap_or(kind);
    let mut matched = Some(ContentMatch::start(last));
    for child in parent
        .content
        .iter()
        .take(range.end_index())
        .skip(range.start_index())
    {
        matched = matched.and_then(|m| m.match_type(child.kind));
    }
    matched.filter(|m| m.valid_end()).map(|_| inside)
}

pub(super) fn wrap(
    tr: &mut Transform,
    range: &NodeRange,
    wrappers: &[Wrapper],
) -> Result<(), TransformError> {
    let mut content: Fragment = Vec::new();
    for wrapper in wrappers.iter().rev() {
        if !content.is_empty() {
            let valid = ContentMatch::start(wrapper.kind)
                .match_fragment(&content)
                .is_some_and(|m| m.valid_end());
            if !valid {
                return Err(StepError(
                    "Wrapper type given to Transform.wrap does not form valid content of its parent wrapper".into(),
                ));
            }
        }
        content = vec![Arc::new(Node::create(
            wrapper.kind,
            &wrapper.attrs,
            content,
        ))];
    }
    let (start, end) = (range.start(), range.end());
    tr.step(Step::ReplaceAround {
        from: start,
        to: end,
        gap_from: start,
        gap_to: end,
        slice: Slice::new(content, 0, 0),
        insert: wrappers.len(),
        structure: true,
    })?;
    Ok(())
}

pub fn can_change_type(doc: &Arc<Node>, pos: usize, kind: NodeKind) -> bool {
    let Ok(resolved) = doc.resolve(pos) else {
        return false;
    };
    let index = resolved.index(resolved.depth());
    resolved
        .parent()
        .can_replace_with(index, index + 1, kind, None)
}

/// Hard breaks stand in for newlines outside code: ProseMirror's
/// `linebreakReplacement`.
fn newline_conversion(kind: NodeKind) -> Option<bool> {
    let pre = kind.is_code();
    let supports_break = ContentMatch::start(kind)
        .match_type(NodeKind::HardBreak)
        .is_some();
    if pre && !supports_break {
        Some(false)
    } else if !pre && supports_break {
        Some(true)
    } else {
        None
    }
}

fn replace_newlines(
    tr: &mut Transform,
    node: &Node,
    pos: usize,
    map_from: usize,
) -> Result<(), TransformError> {
    let mut offset = 0;
    for child in &node.content {
        if child.is_text() {
            let text = child.text_str();
            let bytes = text.as_bytes();
            let mut index = 0;
            while index < bytes.len() {
                let len = match bytes[index] {
                    b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
                    b'\r' | b'\n' => 1,
                    _ => {
                        index += 1;
                        continue;
                    }
                };
                let start = tr
                    .mapping
                    .slice_from(map_from)
                    .map(pos + 1 + offset + index, 1);
                let hard_break =
                    Arc::new(Node::create(NodeKind::HardBreak, &Attrs::new(), Vec::new()));
                tr.replace_with(start, start + len, vec![hard_break])?;
                index += len;
            }
        }
        offset += child.node_size();
    }
    Ok(())
}

fn replace_linebreaks(
    tr: &mut Transform,
    node: &Node,
    pos: usize,
    map_from: usize,
) -> Result<(), TransformError> {
    let mut offset = 0;
    for child in &node.content {
        if child.kind == NodeKind::HardBreak {
            let start = tr.mapping.slice_from(map_from).map(pos + 1 + offset, 1);
            let text = Arc::new(Node::text("\n", Vec::new()));
            tr.replace_with(start, start + 1, vec![text])?;
        }
        offset += child.node_size();
    }
    Ok(())
}

pub(super) fn set_block_type(
    tr: &mut Transform,
    from: usize,
    to: usize,
    kind: NodeKind,
    attrs: &dyn Fn(&Node) -> Attrs,
) -> Result<(), TransformError> {
    if !kind.is_textblock() {
        return Err(StepError(
            "Type given to setBlockType should be a textblock".into(),
        ));
    }
    let map_from = tr.steps.len();
    let mut targets: Vec<(Arc<Node>, usize)> = Vec::new();
    tr.doc.nodes_between(from, to, |node, pos, _, _| {
        if node.is_textblock() {
            targets.push((node.clone(), pos));
            false
        } else {
            true
        }
    });
    for (node, pos) in targets {
        // Compared as given, like ProseMirror's `hasMarkup`, so attributes
        // another type would carry still count as a change.
        let attrs_here = attrs(&node);
        let mapped = tr.mapping.slice_from(map_from).map(pos, 1);
        if (node.kind == kind && node.attrs == attrs_here && node.marks.is_empty())
            || !can_change_type(&tr.doc, mapped, kind)
        {
            continue;
        }
        let convert = newline_conversion(kind);
        if convert == Some(false) {
            replace_linebreaks(tr, &node, pos, map_from)?;
        }
        let at = tr.mapping.slice_from(map_from).map(pos, 1);
        clear_incompatible(tr, at, kind, None, convert.is_none())?;
        let mapping = tr.mapping.slice_from(map_from);
        let start = mapping.map(pos, 1);
        let end = mapping.map(pos + node.node_size(), 1);
        let mut replacement = Node::create(kind, &attrs_here, Vec::new());
        replacement.marks = node.marks.clone();
        tr.step(Step::ReplaceAround {
            from: start,
            to: end,
            gap_from: start + 1,
            gap_to: end - 1,
            slice: Slice::new(vec![Arc::new(replacement)], 0, 0),
            insert: 1,
            structure: true,
        })?;
        if convert == Some(true) {
            replace_newlines(tr, &node, pos, map_from)?;
        }
    }
    Ok(())
}

pub(super) fn set_node_markup(
    tr: &mut Transform,
    pos: usize,
    kind: Option<NodeKind>,
    attrs: &Attrs,
    marks: Option<Vec<Mark>>,
) -> Result<(), TransformError> {
    let Some(node) = tr.doc.node_at(pos).cloned() else {
        return Err(StepError("No node at given position".into()));
    };
    let kind = kind.unwrap_or(node.kind);
    let mut new_node = Node::create(kind, attrs, Vec::new());
    new_node.marks = marks.unwrap_or_else(|| node.marks.clone());
    if node.is_leaf() {
        tr.replace_with(pos, pos + node.node_size(), vec![Arc::new(new_node)])?;
        return Ok(());
    }
    if !crate::model::content::valid_content(kind, &node.content) {
        return Err(StepError(format!(
            "Invalid content for node type {}",
            kind.name()
        )));
    }
    tr.step(Step::ReplaceAround {
        from: pos,
        to: pos + node.node_size(),
        gap_from: pos + 1,
        gap_to: pos + node.node_size() - 1,
        slice: Slice::new(vec![Arc::new(new_node)], 0, 0),
        insert: 1,
        structure: true,
    })?;
    Ok(())
}

/// Whether splitting at `pos` to `depth` is possible, with optional
/// replacement types for the nodes after the split (innermost last).
pub fn can_split(
    doc: &Arc<Node>,
    pos: usize,
    depth: usize,
    types_after: &[Option<Wrapper>],
) -> bool {
    let Ok(resolved) = doc.resolve(pos) else {
        return false;
    };
    let Some(base) = resolved.depth().checked_sub(depth) else {
        return false;
    };
    let parent = resolved.parent();
    let inner_kind = types_after
        .last()
        .and_then(|t| t.as_ref())
        .map_or(parent.kind, |t| t.kind);
    let index = resolved.index(resolved.depth());
    if parent.kind.is_isolating()
        || !parent.can_replace(index, parent.child_count(), &[])
        || !crate::model::content::valid_content(
            inner_kind,
            &cut_by_index(&parent.content, index, parent.child_count()),
        )
    {
        return false;
    }
    let mut i = depth as isize - 2;
    let mut d = resolved.depth() - 1;
    while d > base {
        let node = resolved.node(d);
        let index = resolved.index(d);
        if node.kind.is_isolating() {
            return false;
        }
        let mut rest = cut_by_index(&node.content, index, node.child_count());
        let override_child = types_after.get((i + 1) as usize).and_then(|t| t.as_ref());
        if let Some(over) = override_child {
            if !rest.is_empty() {
                rest[0] = Arc::new(Node::create(over.kind, &over.attrs, Vec::new()));
            }
        }
        let after_kind = if i >= 0 {
            types_after
                .get(i as usize)
                .and_then(|t| t.as_ref())
                .map_or(node.kind, |t| t.kind)
        } else {
            node.kind
        };
        if !node.can_replace(index + 1, node.child_count(), &[])
            || !crate::model::content::valid_content(after_kind, &rest)
        {
            return false;
        }
        d -= 1;
        i -= 1;
    }
    let index = resolved.index_after(base);
    let base_kind = types_after
        .first()
        .and_then(|t| t.as_ref())
        .map_or(resolved.node(base + 1).kind, |t| t.kind);
    resolved
        .node(base)
        .can_replace_with(index, index, base_kind, None)
}

pub(super) fn split(
    tr: &mut Transform,
    pos: usize,
    depth: usize,
    types_after: &[Option<Wrapper>],
) -> Result<(), TransformError> {
    let resolved = tr.doc.resolve(pos)?;
    let Some(base) = resolved.depth().checked_sub(depth) else {
        return Err(super::StepError(format!(
            "Cannot split {depth} levels at depth {}",
            resolved.depth()
        )));
    };
    let mut before: Fragment = Vec::new();
    let mut after: Fragment = Vec::new();
    let mut i = depth as isize - 1;
    for d in (base + 1..=resolved.depth()).rev() {
        before = vec![Arc::new(resolved.node(d).copy(before))];
        let type_after = if i >= 0 {
            types_after.get(i as usize).and_then(|t| t.as_ref())
        } else {
            None
        };
        after = vec![Arc::new(match type_after {
            Some(t) => Node::create(t.kind, &t.attrs, after),
            None => resolved.node(d).copy(after),
        })];
        i -= 1;
    }
    tr.step(Step::Replace {
        from: pos,
        to: pos,
        slice: Slice::new(fragment::append(&before, &after), depth, depth),
        structure: true,
    })?;
    Ok(())
}

pub fn can_join(doc: &Arc<Node>, pos: usize) -> bool {
    let Ok(resolved) = doc.resolve(pos) else {
        return false;
    };
    let index = resolved.index(resolved.depth());
    joinable(
        resolved.node_before().as_deref(),
        resolved.node_after().as_deref(),
    ) && resolved.parent().can_replace(index, index + 1, &[])
}

fn can_append_with_substituted_linebreaks(a: &Node, b: &Node) -> bool {
    if b.content.is_empty() {
        // ProseMirror computes compatibility here but discards the result,
        // so an empty node always passes on to the content check below.
        let _ = compatible_content(a.kind, b.kind);
    }
    let Some(mut matched) = a.content_match_at(a.child_count()) else {
        return false;
    };
    for child in &b.content {
        let substituted = if child.kind == NodeKind::HardBreak {
            NodeKind::Text
        } else {
            child.kind
        };
        let Some(next) = matched.match_type(substituted) else {
            return false;
        };
        matched = next;
        if !a.kind.allows_marks(&child.marks) {
            return false;
        }
    }
    matched.valid_end()
}

pub fn joinable(a: Option<&Node>, b: Option<&Node>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => !a.is_leaf() && can_append_with_substituted_linebreaks(a, b),
        _ => false,
    }
}

/// The nearest position at or around `pos` where two blocks can be joined.
pub fn join_point(doc: &Arc<Node>, pos: usize, dir: isize) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    let mut pos = pos;
    let mut d = resolved.depth();
    loop {
        let mut index = resolved.index(d);
        let (before, after): (Option<Arc<Node>>, Option<Arc<Node>>) = if d == resolved.depth() {
            (resolved.node_before(), resolved.node_after())
        } else if dir > 0 {
            index += 1;
            (
                Some(resolved.node(d + 1).clone()),
                resolved.node(d).maybe_child(index).cloned(),
            )
        } else {
            (
                index
                    .checked_sub(1)
                    .and_then(|i| resolved.node(d).maybe_child(i).cloned()),
                Some(resolved.node(d + 1).clone()),
            )
        };
        if let Some(before_node) = &before {
            if !before_node.is_textblock()
                && joinable(before.as_deref(), after.as_deref())
                && resolved.node(d).can_replace(index, index + 1, &[])
            {
                return Some(pos);
            }
        }
        if d == 0 {
            break;
        }
        pos = if dir < 0 {
            resolved.before(d)
        } else {
            resolved.after(d)
        };
        d -= 1;
    }
    None
}

pub(super) fn join(tr: &mut Transform, pos: usize, depth: usize) -> Result<(), TransformError> {
    let before = tr.doc.resolve(pos - depth)?;
    let before_kind = before.parent().kind;
    let convert = if before_kind.inline_content() {
        newline_conversion(before_kind)
    } else {
        None
    };
    let map_from = tr.steps.len();
    if convert == Some(false) {
        let after = tr.doc.resolve(pos + depth)?;
        if after.depth() == 0 {
            // ProseMirror throws here too: the next node has no content.
            return Err(super::StepError(
                "Nothing to join after the position".into(),
            ));
        }
        let node = after.parent().clone();
        replace_linebreaks(tr, &node, after.before(after.depth()), map_from)?;
    }
    if before_kind.inline_content() {
        let matched = before
            .parent()
            .content_match_at(before.index(before.depth()));
        clear_incompatible(tr, pos + depth - 1, before_kind, matched, convert.is_none())?;
    }
    let mapping = tr.mapping.slice_from(map_from);
    let start = mapping.map(pos - depth, 1);
    let end = mapping.map(pos + depth, -1);
    tr.step(Step::Replace {
        from: start,
        to: end,
        slice: Slice::empty(),
        structure: true,
    })?;
    if convert == Some(true) {
        let full = tr.doc.resolve(start)?;
        let node = full.parent().clone();
        let steps = tr.steps.len();
        replace_newlines(tr, &node, full.before(full.depth()), steps)?;
    }
    Ok(())
}

/// Where a node of `kind` could be inserted at or next to `pos`.
pub fn insert_point(
    doc: &Arc<Node>,
    pos: usize,
    kind: NodeKind,
) -> Result<Option<usize>, TransformError> {
    let resolved = doc.resolve(pos)?;
    let depth = resolved.depth();
    let index = resolved.index(depth);
    if resolved.parent().can_replace_with(index, index, kind, None) {
        return Ok(Some(pos));
    }
    if resolved.parent_offset == 0 {
        for d in (0..depth).rev() {
            let index = resolved.index(d);
            if resolved.node(d).can_replace_with(index, index, kind, None) {
                return Ok(Some(resolved.before(d + 1)));
            }
            if index > 0 {
                return Ok(None);
            }
        }
    }
    if resolved.parent_offset == resolved.parent().content_size() {
        for d in (0..depth).rev() {
            let index = resolved.index_after(d);
            if resolved.node(d).can_replace_with(index, index, kind, None) {
                return Ok(Some(resolved.after(d + 1)));
            }
            if index < resolved.node(d).child_count() {
                return Ok(None);
            }
        }
    }
    Ok(None)
}

/// Where a dragged slice could be dropped near `pos`.
pub fn drop_point(doc: &Arc<Node>, pos: usize, slice: &Slice) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    if slice.content.is_empty() {
        return Some(pos);
    }
    let mut content = slice.content.clone();
    for _ in 0..slice.open_start {
        content = content.first()?.content.clone();
    }
    let passes = if slice.open_start == 0 && slice.size() > 0 {
        2
    } else {
        1
    };
    for pass in 1..=passes {
        for d in (0..=resolved.depth()).rev() {
            let bias: isize = if d == resolved.depth() {
                0
            } else if resolved.pos * 2 <= resolved.start(d + 1) + resolved.end(d + 1) {
                -1
            } else {
                1
            };
            let insert_pos = resolved.index(d) + usize::from(bias > 0);
            let parent = resolved.node(d);
            let fits = if pass == 1 {
                parent.can_replace(insert_pos, insert_pos, &content)
            } else {
                let first = content.first()?;
                parent
                    .content_match_at(insert_pos)
                    .and_then(|m| m.find_wrapping(first.kind))
                    .and_then(|wrapping| wrapping.first().copied())
                    .is_some_and(|outer| {
                        parent.can_replace_with(insert_pos, insert_pos, outer, None)
                    })
            };
            if fits {
                return Some(match bias {
                    0 => resolved.pos,
                    b if b < 0 => resolved.before(d + 1),
                    _ => resolved.after(d + 1),
                });
            }
        }
    }
    None
}
