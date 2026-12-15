//! prosemirror-commands, as TipTap calls them: without a view, so "at the
//! start of a textblock" means parent offset zero rather than a layout
//! question. Also the small TipTap commands that only move the selection.

use super::{ok, resolve, Cx};
use crate::history;
use crate::model::{Attrs, Fragment, Mark, Node, NodeKind, ResolvedPos, Slice};
use crate::state::Selection;
use crate::transform::{
    can_join, can_split, find_wrapping, join_point, lift_target, replace_step, Step, Wrapper,
};
use std::sync::Arc;

pub(super) fn delete_selection(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    if selection.empty() {
        return false;
    }
    // TipTap widens the range over inline nodes with text content; this
    // schema has none (inline nodes are all leaves), so the range stands.
    if cx.dispatch {
        if cx
            .tr
            .delete_range(selection.from(), selection.to())
            .is_err()
        {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// The cursor when it sits at the start of its textblock.
fn at_block_start(cx: &Cx) -> Option<ResolvedPos> {
    let selection = cx.selection();
    let pos = selection.cursor_pos()?;
    let cursor = resolve(&cx.doc(), pos)?;
    (cursor.parent_offset == 0).then_some(cursor)
}

fn at_block_end(cx: &Cx) -> Option<ResolvedPos> {
    let selection = cx.selection();
    let pos = selection.cursor_pos()?;
    let cursor = resolve(&cx.doc(), pos)?;
    (cursor.parent_offset >= cursor.parent().content_size()).then_some(cursor)
}

pub(super) fn find_cut_before(pos: &ResolvedPos) -> Option<ResolvedPos> {
    if !pos.parent().kind.is_isolating() {
        for depth in (0..pos.depth()).rev() {
            if pos.index(depth) > 0 {
                return resolve(pos.doc(), pos.before(depth + 1));
            }
            if pos.node(depth).kind.is_isolating() {
                break;
            }
        }
    }
    None
}

pub(super) fn find_cut_after(pos: &ResolvedPos) -> Option<ResolvedPos> {
    if !pos.parent().kind.is_isolating() {
        for depth in (0..pos.depth()).rev() {
            let parent = pos.node(depth);
            if pos.index(depth) + 1 < parent.child_count() {
                return resolve(pos.doc(), pos.after(depth + 1));
            }
            if parent.kind.is_isolating() {
                break;
            }
        }
    }
    None
}

/// Whether a textblock starts (or ends) `node`, descending first (or last)
/// children; with `only`, every level must have a single child.
fn textblock_at(node: &Node, end: bool, only: bool) -> bool {
    let mut scan = Some(node);
    while let Some(node) = scan {
        if node.is_textblock() {
            return true;
        }
        if only && node.child_count() != 1 {
            return false;
        }
        scan = if end {
            node.last_child().map(|n| n.as_ref())
        } else {
            node.first_child().map(|n| n.as_ref())
        };
    }
    false
}

/// Size, from and to of a replace step, for the "does it delete more than
/// it inserts" checks.
fn step_shape(step: &Step) -> Option<(usize, usize, usize)> {
    match step {
        Step::Replace {
            from, to, slice, ..
        }
        | Step::ReplaceAround {
            from, to, slice, ..
        } => Some((slice.size(), *from, *to)),
        _ => None,
    }
}

fn lift_cursor_block(cx: &mut Cx, cursor: &ResolvedPos) -> bool {
    let Some(range) = cursor.block_range(cursor) else {
        return false;
    };
    let Some(target) = lift_target(&range) else {
        return false;
    };
    if cx.dispatch {
        if cx.tr.lift(&range, target).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn join_backward(cx: &mut Cx) -> bool {
    let Some(cursor) = at_block_start(cx) else {
        return false;
    };
    let Some(cut) = find_cut_before(&cursor) else {
        return lift_cursor_block(cx, &cursor);
    };
    let Some(before) = cut.node_before() else {
        return false;
    };
    if delete_barrier(cx, &cut, -1) {
        return true;
    }
    if cursor.parent().content_size() == 0
        && (textblock_at(&before, true, false) || Selection::is_selectable(&before))
    {
        let doc = cx.doc();
        let mut depth = cursor.depth();
        loop {
            let step = replace_step(
                &doc,
                cursor.before(depth),
                cursor.after(depth),
                Slice::empty(),
            )
            .ok()
            .flatten();
            if let Some(step) = step {
                if let Some((size, from, to)) = step_shape(&step) {
                    if size < to - from {
                        if cx.dispatch {
                            if cx.tr.step(step).is_err() {
                                return cx.fail();
                            }
                            let new_doc = cx.doc();
                            let selection = if textblock_at(&before, true, false) {
                                let pos = cx.tr.mapping.map(cut.pos, -1);
                                resolve(&new_doc, pos)
                                    .and_then(|p| Selection::find_from(&p, -1, false))
                            } else {
                                Selection::node(&new_doc, cut.pos - before.node_size())
                            };
                            if let Some(selection) = selection {
                                cx.tr.set_selection(selection);
                            }
                            cx.tr.scroll_into_view();
                        }
                        return true;
                    }
                }
            }
            if depth == 1 || cursor.node(depth - 1).child_count() > 1 {
                break;
            }
            depth -= 1;
        }
    }
    if before.is_atom() && cut.depth() + 1 == cursor.depth() {
        if cx.dispatch {
            if cx.tr.delete(cut.pos - before.node_size(), cut.pos).is_err() {
                return cx.fail();
            }
            cx.tr.scroll_into_view();
        }
        return true;
    }
    false
}

pub(super) fn join_forward(cx: &mut Cx) -> bool {
    let Some(cursor) = at_block_end(cx) else {
        return false;
    };
    let Some(cut) = find_cut_after(&cursor) else {
        return false;
    };
    let Some(after) = cut.node_after() else {
        return false;
    };
    if delete_barrier(cx, &cut, 1) {
        return true;
    }
    if cursor.parent().content_size() == 0
        && (textblock_at(&after, false, false) || Selection::is_selectable(&after))
    {
        let doc = cx.doc();
        let step = replace_step(
            &doc,
            cursor.before(cursor.depth()),
            cursor.after(cursor.depth()),
            Slice::empty(),
        )
        .ok()
        .flatten();
        if let Some(step) = step {
            if let Some((size, from, to)) = step_shape(&step) {
                if size < to - from {
                    if cx.dispatch {
                        if cx.tr.step(step).is_err() {
                            return cx.fail();
                        }
                        let new_doc = cx.doc();
                        let pos = cx.tr.mapping.map(cut.pos, 1);
                        let selection = if textblock_at(&after, false, false) {
                            resolve(&new_doc, pos).and_then(|p| Selection::find_from(&p, 1, false))
                        } else {
                            Selection::node(&new_doc, pos)
                        };
                        if let Some(selection) = selection {
                            cx.tr.set_selection(selection);
                        }
                        cx.tr.scroll_into_view();
                    }
                    return true;
                }
            }
        }
    }
    if after.is_atom() && cut.depth() + 1 == cursor.depth() {
        if cx.dispatch {
            if cx.tr.delete(cut.pos, cut.pos + after.node_size()).is_err() {
                return cx.fail();
            }
            cx.tr.scroll_into_view();
        }
        return true;
    }
    false
}

pub(super) fn join_textblock_backward(cx: &mut Cx) -> bool {
    let Some(cursor) = at_block_start(cx) else {
        return false;
    };
    match find_cut_before(&cursor) {
        Some(cut) => join_textblocks_around(cx, &cut),
        None => false,
    }
}

pub(super) fn join_textblock_forward(cx: &mut Cx) -> bool {
    let Some(cursor) = at_block_end(cx) else {
        return false;
    };
    match find_cut_after(&cursor) {
        Some(cut) => join_textblocks_around(cx, &cut),
        None => false,
    }
}

fn join_textblocks_around(cx: &mut Cx, cut: &ResolvedPos) -> bool {
    let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else {
        return false;
    };
    let mut before_text = before;
    let mut before_pos = cut.pos - 1;
    while !before_text.is_textblock() {
        if before_text.kind.is_isolating() {
            return false;
        }
        let Some(child) = before_text.last_child().cloned() else {
            return false;
        };
        before_text = child;
        before_pos -= 1;
    }
    let mut after_text = after;
    let mut after_pos = cut.pos + 1;
    while !after_text.is_textblock() {
        if after_text.kind.is_isolating() {
            return false;
        }
        let Some(child) = after_text.first_child().cloned() else {
            return false;
        };
        after_text = child;
        after_pos += 1;
    }
    let doc = cx.doc();
    let Some(step) = replace_step(&doc, before_pos, after_pos, Slice::empty())
        .ok()
        .flatten()
    else {
        return false;
    };
    let Some((size, from, _)) = step_shape(&step) else {
        return false;
    };
    if from != before_pos
        || (matches!(step, Step::Replace { .. }) && size >= after_pos - before_pos)
    {
        return false;
    }
    if cx.dispatch {
        if cx.tr.step(step).is_err() {
            return cx.fail();
        }
        cx.tr.set_selection(Selection::cursor(before_pos));
        cx.tr.scroll_into_view();
    }
    true
}

fn join_maybe_clear(cx: &mut Cx, pos: &ResolvedPos) -> bool {
    let (Some(before), Some(after)) = (pos.node_before(), pos.node_after()) else {
        return false;
    };
    let index = pos.index(pos.depth());
    if !crate::model::content::compatible_content(before.kind, after.kind) {
        return false;
    }
    let parent = pos.parent().clone();
    if before.content_size() == 0 && index > 0 && parent.can_replace(index - 1, index, &[]) {
        if cx.dispatch {
            if cx.tr.delete(pos.pos - before.node_size(), pos.pos).is_err() {
                return cx.fail();
            }
            cx.tr.scroll_into_view();
        }
        return true;
    }
    if !parent.can_replace(index, index + 1, &[])
        || !(after.is_textblock() || can_join(pos.doc(), pos.pos))
    {
        return false;
    }
    if cx.dispatch {
        if cx.tr.join(pos.pos, 1).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

fn delete_barrier(cx: &mut Cx, cut: &ResolvedPos, dir: isize) -> bool {
    let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else {
        return false;
    };
    let isolated = before.kind.is_isolating() || after.kind.is_isolating();
    if !isolated && join_maybe_clear(cx, cut) {
        return true;
    }
    let cut_index = cut.index(cut.depth());
    let can_del_after = !isolated && cut.parent().can_replace(cut_index, cut_index + 1, &[]);
    if can_del_after {
        if let Some(matched) = before.content_match_at(before.child_count()) {
            if let Some(conn) = matched.find_wrapping(after.kind) {
                let first = conn.first().copied().unwrap_or(after.kind);
                if matched.match_type(first).is_some_and(|m| m.valid_end()) {
                    if cx.dispatch {
                        let end = cut.pos + after.node_size();
                        let mut wrap: Fragment = Vec::new();
                        for kind in conn.iter().rev() {
                            wrap = vec![Arc::new(Node::create(*kind, &Attrs::new(), wrap))];
                        }
                        wrap = vec![Arc::new(before.copy(wrap))];
                        let step = Step::ReplaceAround {
                            from: cut.pos - 1,
                            to: end,
                            gap_from: cut.pos,
                            gap_to: end,
                            slice: Slice::new(wrap, 1, 0),
                            insert: conn.len(),
                            structure: true,
                        };
                        if cx.tr.step(step).is_err() {
                            return cx.fail();
                        }
                        let doc = cx.doc();
                        if let Some(join_at) = resolve(&doc, end + 2 * conn.len()) {
                            if join_at.node_after().is_some_and(|n| n.kind == before.kind)
                                && can_join(&doc, join_at.pos)
                            {
                                let step = cx.tr.join(join_at.pos, 1).map(|_| ());
                                cx.track(step);
                            }
                        }
                        cx.tr.scroll_into_view();
                    }
                    return true;
                }
            }
        }
    }
    let sel_after = if after.kind.is_isolating() || (dir > 0 && isolated) {
        None
    } else {
        Selection::find_from(cut, 1, false)
    };
    if let Some(sel_after) = sel_after {
        let doc = cx.doc();
        let range = resolve(&doc, sel_after.from())
            .zip(resolve(&doc, sel_after.to()))
            .and_then(|(from, to)| from.block_range(&to));
        if let Some(range) = range {
            if let Some(target) = lift_target(&range) {
                if target >= cut.depth() {
                    if cx.dispatch {
                        if cx.tr.lift(&range, target).is_err() {
                            return cx.fail();
                        }
                        cx.tr.scroll_into_view();
                    }
                    return true;
                }
            }
        }
    }
    if can_del_after && textblock_at(&after, false, true) && textblock_at(&before, true, false) {
        let mut wrap: Vec<Arc<Node>> = Vec::new();
        let mut at = before.clone();
        loop {
            wrap.push(at.clone());
            if at.is_textblock() {
                break;
            }
            let Some(last) = at.last_child().cloned() else {
                return false;
            };
            at = last;
        }
        let mut after_text = after.clone();
        let mut after_depth = 1;
        while !after_text.is_textblock() {
            let Some(first) = after_text.first_child().cloned() else {
                return false;
            };
            after_text = first;
            after_depth += 1;
        }
        if at.can_replace(at.child_count(), at.child_count(), &after_text.content) {
            if cx.dispatch {
                let mut end: Fragment = Vec::new();
                for node in wrap.iter().rev() {
                    end = vec![Arc::new(node.copy(end))];
                }
                let step = Step::ReplaceAround {
                    from: cut.pos - wrap.len(),
                    to: cut.pos + after.node_size(),
                    gap_from: cut.pos + after_depth,
                    gap_to: cut.pos + after.node_size() - after_depth,
                    slice: Slice::new(end, wrap.len(), 0),
                    insert: 0,
                    structure: true,
                };
                if cx.tr.step(step).is_err() {
                    return cx.fail();
                }
                cx.tr.scroll_into_view();
            }
            return true;
        }
    }
    false
}

pub(super) fn select_node_backward(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    if !selection.empty() {
        return false;
    }
    let doc = cx.doc();
    let Some(head) = resolve(&doc, selection.head) else {
        return false;
    };
    let mut cut = Some(head.clone());
    if head.parent().is_textblock() {
        if head.parent_offset > 0 {
            return false;
        }
        cut = find_cut_before(&head);
    }
    let Some(cut) = cut else {
        return false;
    };
    let Some(node) = cut.node_before() else {
        return false;
    };
    if !Selection::is_selectable(&node) {
        return false;
    }
    if cx.dispatch {
        if let Some(selection) = Selection::node(&doc, cut.pos - node.node_size()) {
            cx.tr.set_selection(selection);
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn select_node_forward(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    if !selection.empty() {
        return false;
    }
    let doc = cx.doc();
    let Some(head) = resolve(&doc, selection.head) else {
        return false;
    };
    let mut cut = Some(head.clone());
    if head.parent().is_textblock() {
        if head.parent_offset < head.parent().content_size() {
            return false;
        }
        cut = find_cut_after(&head);
    }
    let Some(cut) = cut else {
        return false;
    };
    let Some(node) = cut.node_after() else {
        return false;
    };
    if !Selection::is_selectable(&node) {
        return false;
    }
    if cx.dispatch {
        if let Some(selection) = Selection::node(&doc, cut.pos) {
            cx.tr.set_selection(selection);
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn join_up(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let node_sel = selection.is_node();
    let point = if node_sel {
        let is_textblock = selection
            .selected_node(&doc)
            .is_some_and(|n| n.is_textblock());
        if is_textblock || !can_join(&doc, selection.from()) {
            return false;
        }
        selection.from()
    } else {
        match join_point(&doc, selection.from(), -1) {
            Some(point) => point,
            None => return false,
        }
    };
    if cx.dispatch {
        let before_size = resolve(&doc, point)
            .and_then(|p| p.node_before())
            .map(|n| n.node_size());
        if cx.tr.join(point, 1).is_err() {
            return cx.fail();
        }
        if node_sel {
            if let Some(size) = before_size {
                let new_doc = cx.doc();
                if let Some(selection) = Selection::node(&new_doc, point - size) {
                    cx.tr.set_selection(selection);
                }
            }
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn join_down(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let point = if selection.is_node() {
        let is_textblock = selection
            .selected_node(&doc)
            .is_some_and(|n| n.is_textblock());
        if is_textblock || !can_join(&doc, selection.to()) {
            return false;
        }
        selection.to()
    } else {
        match join_point(&doc, selection.to(), 1) {
            Some(point) => point,
            None => return false,
        }
    };
    if cx.dispatch {
        if cx.tr.join(point, 1).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// TipTap's `joinItemBackward` / `joinItemForward`.
pub(super) fn join_item(cx: &mut Cx, dir: isize) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let Some(point) = join_point(&doc, selection.from(), dir) else {
        return false;
    };
    // TipTap joins even when not dispatching, inside a try.
    ok(cx.tr.join(point, 2))
}

/// prosemirror-commands' `lift`.
pub(super) fn lift_selection(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let range = resolve(&doc, selection.from())
        .zip(resolve(&doc, selection.to()))
        .and_then(|(from, to)| from.block_range(&to));
    let Some(range) = range else {
        return false;
    };
    let Some(target) = lift_target(&range) else {
        return false;
    };
    if cx.dispatch {
        if cx.tr.lift(&range, target).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn newline_in_code(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let (Some(head), Some(anchor)) = (
        resolve(&doc, selection.head),
        resolve(&doc, selection.anchor),
    ) else {
        return false;
    };
    if !head.parent().kind.is_code() || !head.same_parent(&anchor) {
        return false;
    }
    if cx.dispatch {
        if cx.tr.insert_text("\n", None).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// ProseMirror's `defaultBlockAt`: the first textblock type a content match
/// accepts (none of this schema's textblocks have required attributes).
pub(super) fn default_block_at(matched: Option<crate::model::ContentMatch>) -> Option<NodeKind> {
    matched?
        .edges()
        .into_iter()
        .map(|(kind, _)| kind)
        .find(|kind| kind.is_textblock())
}

pub(super) fn exit_code(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let (Some(head), Some(anchor)) = (
        resolve(&doc, selection.head),
        resolve(&doc, selection.anchor),
    ) else {
        return false;
    };
    if !head.parent().kind.is_code() || !head.same_parent(&anchor) || head.depth() == 0 {
        return false;
    }
    let above = head.node(head.depth() - 1);
    let after = head.index_after(head.depth() - 1);
    let Some(kind) = default_block_at(above.content_match_at(after)) else {
        return false;
    };
    if !above.can_replace_with(after, after, kind, None) {
        return false;
    }
    if cx.dispatch {
        let pos = head.after(head.depth());
        let Some(node) = crate::model::content::create_and_fill(kind, &Attrs::new(), Vec::new())
        else {
            return false;
        };
        if cx.tr.replace_with(pos, pos, vec![node]).is_err() {
            return cx.fail();
        }
        let new_doc = cx.doc();
        if let Some(resolved) = resolve(&new_doc, pos) {
            cx.tr.set_selection(Selection::near(&resolved, 1));
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn create_paragraph_near(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    if selection.is_all() || from.parent().inline_content() || to.parent().inline_content() {
        return false;
    }
    let Some(kind) = default_block_at(to.parent().content_match_at(to.index_after(to.depth())))
    else {
        return false;
    };
    if cx.dispatch {
        let side = if from.parent_offset == 0 && to.index(to.depth()) < to.parent().child_count() {
            from.pos
        } else {
            to.pos
        };
        let Some(node) = crate::model::content::create_and_fill(kind, &Attrs::new(), Vec::new())
        else {
            return false;
        };
        if cx.tr.insert(side, vec![node]).is_err() {
            return cx.fail();
        }
        cx.tr.set_selection(Selection::cursor(side + 1));
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn lift_empty_block(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let Some(pos) = selection.cursor_pos() else {
        return false;
    };
    let doc = cx.doc();
    let Some(cursor) = resolve(&doc, pos) else {
        return false;
    };
    if cursor.parent().content_size() > 0 {
        return false;
    }
    if cursor.depth() > 1 && cursor.after(cursor.depth()) != cursor.end(cursor.depth() - 1) {
        let before = cursor.before(cursor.depth());
        if can_split(&doc, before, 1, &[]) {
            if cx.dispatch {
                if cx.tr.split(before, 1, &[]).is_err() {
                    return cx.fail();
                }
                cx.tr.scroll_into_view();
            }
            return true;
        }
    }
    lift_cursor_block(cx, &cursor)
}

/// The marks typing should continue with after a split: TipTap keeps the
/// splittable ones (all but link).
fn ensure_split_marks(
    cx: &mut Cx,
    stored: Option<Vec<Mark>>,
    selection: Selection,
    doc: &Arc<Node>,
) {
    let marks = match stored {
        Some(marks) => Some(marks),
        None => {
            let to = resolve(doc, selection.to());
            let from = resolve(doc, selection.from());
            match (from, to) {
                (Some(from), Some(to)) if to.parent_offset > 0 => Some(from.marks()),
                _ => None,
            }
        }
    };
    if let Some(marks) = marks {
        let filtered = marks.into_iter().filter(is_splittable).collect();
        cx.tr.ensure_marks(filtered);
    }
}

pub(super) fn is_splittable(mark: &Mark) -> bool {
    mark.kind != crate::model::MarkKind::Link
}

/// TipTap's `splitBlock`.
pub(super) fn split_block(cx: &mut Cx, keep_marks: bool) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let stored = cx.tr.stored_marks().cloned();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    let new_attrs = from.parent().attrs.clone();
    if selection.is_node() && selection.selected_node(&doc).is_some_and(|n| n.is_block()) {
        if from.parent_offset == 0 || !can_split(&doc, from.pos, 1, &[]) {
            return false;
        }
        if cx.dispatch {
            if keep_marks {
                ensure_split_marks(cx, stored, selection, &doc);
            }
            if cx.tr.split(from.pos, 1, &[]).is_err() {
                return cx.fail();
            }
            cx.tr.scroll_into_view();
        }
        return true;
    }
    if !from.parent().is_block() {
        return false;
    }
    let at_end = to.parent_offset == to.parent().content_size();
    let deflt = if from.depth() == 0 {
        None
    } else {
        default_block_at(
            from.node(from.depth() - 1)
                .content_match_at(from.index_after(from.depth() - 1)),
        )
    };
    let mut types: Option<Vec<Option<Wrapper>>> = match (at_end, deflt) {
        (true, Some(kind)) => Some(vec![Some(Wrapper::with_attrs(kind, new_attrs.clone()))]),
        _ => None,
    };
    let split_pos = cx.tr.mapping.map(from.pos, 1);
    let tr_doc = cx.doc();
    let mut can = can_split(&tr_doc, split_pos, 1, types.as_deref().unwrap_or(&[]));
    if types.is_none() && !can {
        let fallback: Vec<Option<Wrapper>> = deflt
            .map(|k| vec![Some(Wrapper::new(k))])
            .unwrap_or_default();
        if can_split(&tr_doc, split_pos, 1, &fallback) {
            can = true;
            types = deflt.map(|kind| vec![Some(Wrapper::with_attrs(kind, new_attrs.clone()))]);
        }
    }
    if cx.dispatch {
        if can {
            if selection.is_text() && cx.tr.delete_selection().is_err() {
                return cx.fail();
            }
            let split_pos = cx.tr.mapping.map(from.pos, 1);
            if cx
                .tr
                .split(split_pos, 1, types.as_deref().unwrap_or(&[]))
                .is_err()
            {
                return cx.fail();
            }
            if let Some(deflt) = deflt {
                if !at_end && from.parent_offset == 0 && from.parent().kind != deflt {
                    let first = cx.tr.mapping.map(from.before(from.depth()), 1);
                    let new_doc = cx.doc();
                    if let Some(first_pos) = resolve(&new_doc, first) {
                        let index = first_pos.index(first_pos.depth());
                        if from.node(from.depth() - 1).can_replace_with(
                            index,
                            index + 1,
                            deflt,
                            None,
                        ) {
                            let step = cx
                                .tr
                                .set_node_markup(first, Some(deflt), &Attrs::new(), None)
                                .map(|_| ());
                            cx.track(step);
                        }
                    }
                }
            }
        }
        if keep_marks {
            ensure_split_marks(cx, stored, selection, &doc);
        }
        cx.tr.scroll_into_view();
    }
    can
}

pub(super) fn select_all(cx: &mut Cx) -> bool {
    if cx.dispatch {
        let doc = cx.doc();
        cx.tr.set_selection(Selection::all(&doc));
    }
    true
}

pub(super) fn select_parent_node(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let Some(from) = resolve(&doc, selection.from()) else {
        return false;
    };
    let same = from.shared_depth(selection.to());
    if same == 0 {
        return false;
    }
    let pos = from.before(same);
    if cx.dispatch {
        if let Some(selection) = Selection::node(&doc, pos) {
            cx.tr.set_selection(selection);
        }
    }
    true
}

pub(super) fn select_textblock_side(cx: &mut Cx, side: isize) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let pos = if side < 0 {
        selection.from()
    } else {
        selection.to()
    };
    let Some(resolved) = resolve(&doc, pos) else {
        return false;
    };
    let mut depth = resolved.depth();
    while resolved.node(depth).is_inline() {
        if depth == 0 {
            return false;
        }
        depth -= 1;
    }
    if !resolved.node(depth).is_textblock() {
        return false;
    }
    if cx.dispatch {
        let target = if side < 0 {
            resolved.start(depth)
        } else {
            resolved.end(depth)
        };
        cx.tr.set_selection(Selection::cursor(target));
    }
    true
}

/// prosemirror-commands' `wrapIn`.
pub(super) fn wrap_in(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let range = resolve(&doc, selection.from())
        .zip(resolve(&doc, selection.to()))
        .and_then(|(from, to)| from.block_range(&to));
    let Some(range) = range else {
        return false;
    };
    let Some(wrapping) = find_wrapping(&range, kind, attrs) else {
        return false;
    };
    if cx.dispatch {
        if cx.tr.wrap(&range, &wrapping).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// prosemirror-commands' `setBlockType`.
pub(super) fn set_block_type(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    let selection = cx.selection();
    let doc = cx.doc();
    let (from, to) = (selection.from(), selection.to());
    let mut applicable = false;
    doc.nodes_between(from, to, |node, pos, _, _| {
        if applicable {
            return false;
        }
        // ProseMirror's hasMarkup compares against the attributes as given,
        // not as the schema would complete them.
        if !node.is_textblock()
            || (node.kind == kind && node.attrs == *attrs && node.marks.is_empty())
        {
            return true;
        }
        if node.kind == kind {
            applicable = true;
        } else if let Some(resolved) = resolve(&doc, pos) {
            let index = resolved.index(resolved.depth());
            applicable = resolved
                .parent()
                .can_replace_with(index, index + 1, kind, None);
        }
        true
    });
    if !applicable {
        return false;
    }
    if cx.dispatch {
        let attrs = attrs.clone();
        if cx
            .tr
            .set_block_type(from, to, kind, &move |_| attrs.clone())
            .is_err()
        {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

pub(super) fn undo_input_rule(cx: &mut Cx) -> bool {
    let Some(undoable) = cx.state.input_rule.clone() else {
        return false;
    };
    if cx.dispatch {
        for index in (0..undoable.steps.len()).rev() {
            let Some(doc) = undoable.docs.get(index) else {
                return false;
            };
            let Ok(inverted) = undoable.steps[index].invert(doc) else {
                return false;
            };
            if cx.tr.step(inverted).is_err() {
                return cx.fail();
            }
        }
        if undoable.text.is_empty() {
            if cx.tr.delete(undoable.from, undoable.to).is_err() {
                return cx.fail();
            }
        } else {
            let doc = cx.doc();
            let marks = resolve(&doc, undoable.from)
                .map(|p| p.marks())
                .unwrap_or_default();
            let text = Arc::new(Node::text(undoable.text.as_str(), marks));
            if cx
                .tr
                .replace_with(undoable.from, undoable.to, vec![text])
                .is_err()
            {
                return cx.fail();
            }
        }
    }
    true
}

/// TipTap's `cut(range, target)`: moves content within the document.
pub(super) fn move_range(cx: &mut Cx, from: usize, to: usize, target: usize) -> bool {
    let doc = cx.state.doc.clone();
    let content = crate::model::fragment::cut(&doc.content, from, to);
    if cx.tr.delete_range(from, to).is_err() {
        return cx.fail();
    }
    let new_pos = cx.tr.mapping.map(target, 1);
    if cx.tr.insert(new_pos, content).is_err() {
        return cx.fail();
    }
    cx.tr
        .set_selection(Selection::cursor(new_pos.saturating_sub(1)));
    true
}

fn text_bounds(cx: &Cx) -> (usize, usize) {
    let doc = cx.doc();
    (
        Selection::at_start(&doc).from(),
        Selection::at_end(&doc).to(),
    )
}

pub(super) fn set_text_selection(cx: &mut Cx, from: usize, to: usize) -> bool {
    if cx.dispatch {
        let (min, max) = text_bounds(cx);
        let clamp = |pos: usize| pos.clamp(min, max.max(min));
        cx.tr
            .set_selection(Selection::text_unchecked(clamp(from), clamp(to)));
    }
    true
}

pub(super) fn set_node_selection(cx: &mut Cx, pos: usize) -> bool {
    if cx.dispatch {
        let doc = cx.doc();
        let pos = pos.min(doc.content_size());
        match Selection::node(&doc, pos) {
            Some(selection) => {
                cx.tr.set_selection(selection);
            }
            None => return false,
        }
    }
    true
}

/// TipTap's `focus`. Focusing is the view's job; what remains is moving the
/// caret when a position is given.
pub(super) fn focus(cx: &mut Cx, pos: Option<usize>) -> bool {
    let Some(pos) = pos else {
        return true;
    };
    if cx.dispatch {
        let (min, max) = text_bounds(cx);
        let pos = pos.clamp(min, max.max(min));
        let selection = Selection::text_unchecked(pos, pos);
        if cx.state.selection != selection {
            cx.tr.set_selection(selection);
        }
    }
    true
}

pub(super) fn history(cx: &mut Cx, redo: bool) -> bool {
    let state = cx.state;
    let possible = if redo {
        history::can_redo(state)
    } else {
        history::can_undo(state)
    };
    if !possible {
        return false;
    }
    if cx.dispatch {
        // History builds its transaction from the state, as prosemirror-history
        // does from `state.tr`; it replaces the shared one, which is still
        // empty when undo runs on its own.
        let made = if redo {
            history::redo(state)
        } else {
            history::undo(state)
        };
        if let Some(tr) = made {
            *cx.tr = tr;
        }
    }
    true
}
