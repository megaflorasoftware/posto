//! Mark commands: TipTap's toggleMark, setMark, unsetMark, unsetAllMarks
//! and extendMarkRange.

use super::active::{get_mark_attributes, is_mark_active};
use super::{resolve, Cx};
use crate::model::schema::MARK_ORDER;
use crate::model::{Attrs, Mark, MarkKind, Node, ResolvedPos};
use crate::state::Selection;
use crate::transform::MarkFilter;
use serde_json::Value;
use std::sync::Arc;

fn merged(base: &Attrs, over: &Attrs) -> Attrs {
    let mut attrs = base.clone();
    for (key, value) in over {
        attrs.insert(key.clone(), value.clone());
    }
    attrs
}

pub(super) fn toggle_mark(
    cx: &mut Cx,
    kind: MarkKind,
    attrs: &Attrs,
    extend_empty_mark_range: bool,
) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let stored = cx.tr.stored_marks().cloned();
    if is_mark_active(&doc, &selection, stored.as_deref(), Some(kind), attrs) {
        unset_mark(cx, kind, extend_empty_mark_range)
    } else {
        set_mark(cx, kind, attrs)
    }
}

pub(super) fn set_mark(cx: &mut Cx, kind: MarkKind, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let stored = cx.tr.stored_marks().cloned();
    let selection = cx.selection();
    if cx.dispatch {
        if selection.empty() {
            let old = get_mark_attributes(&doc, &selection, stored.as_deref(), kind);
            cx.tr
                .add_stored_mark(&Mark::new(kind, &merged(&old, attrs)));
        } else {
            let (from, to) = (selection.from(), selection.to());
            let mut additions: Vec<(usize, usize, Mark)> = Vec::new();
            doc.nodes_between(from, to, |node, pos, _, _| {
                let trimmed_from = pos.max(from);
                let trimmed_to = (pos + node.node_size()).min(to);
                if node.marks.iter().any(|m| m.kind == kind) {
                    for mark in node.marks.iter().filter(|m| m.kind == kind) {
                        additions.push((
                            trimmed_from,
                            trimmed_to,
                            Mark::new(kind, &merged(&mark.attrs, attrs)),
                        ));
                    }
                } else {
                    additions.push((trimmed_from, trimmed_to, Mark::new(kind, attrs)));
                }
                true
            });
            for (from, to, mark) in additions {
                let step = cx.tr.add_mark(from, to, &mark).map(|_| ());
                cx.track(step);
            }
        }
    }
    can_set_mark(cx, &doc, stored.as_deref(), kind)
}

/// TipTap's `canSetMark`: reads the selection from the transaction but the
/// document and stored marks from the state the command started with.
fn can_set_mark(cx: &Cx, doc: &Arc<Node>, stored: Option<&[Mark]>, kind: MarkKind) -> bool {
    let selection = cx.selection();
    if let Some(pos) = selection.cursor_pos() {
        let tr_doc = cx.doc();
        let Some(cursor) = resolve(&tr_doc, pos) else {
            return false;
        };
        let current: Vec<Mark> = match stored {
            Some(marks) => marks.to_vec(),
            None => cursor.marks(),
        };
        let in_set = current.iter().any(|m| m.kind == kind);
        return cursor.parent().kind.allows_mark(kind)
            && (in_set || !current.iter().any(|m| m.kind.excludes(kind)));
    }
    let (from, to) = (selection.from(), selection.to());
    let mut supports = false;
    if let Some(start) = resolve(doc, from) {
        if start.depth() == 0 {
            supports = doc.inline_content() && doc.kind.allows_mark(kind);
        }
    }
    doc.nodes_between(from, to, |node, _, parent, _| {
        if supports {
            return false;
        }
        if node.is_inline() {
            let parent_allows = parent.is_none_or(|p| p.kind.allows_mark(kind));
            let marks_allow = node.marks.iter().any(|m| m.kind == kind)
                || !node.marks.iter().any(|m| m.kind.excludes(kind));
            supports = parent_allows && marks_allow;
        }
        !supports
    });
    supports
}

pub(super) fn unset_mark(cx: &mut Cx, kind: MarkKind, extend_empty_mark_range: bool) -> bool {
    if !cx.dispatch {
        return true;
    }
    let doc = cx.doc();
    let selection = cx.selection();
    let (mut from, mut to) = (selection.from(), selection.to());
    if selection.empty() && extend_empty_mark_range {
        if let Some(start) = resolve(&doc, from) {
            let attrs = start
                .marks()
                .into_iter()
                .find(|m| m.kind == kind)
                .map(|m| m.attrs);
            if let Some((range_from, range_to)) = get_mark_range(&start, kind, attrs.as_ref()) {
                from = range_from;
                to = range_to;
            }
        }
    }
    let step = cx
        .tr
        .remove_mark(from, to, MarkFilter::Kind(kind))
        .map(|_| ());
    cx.track(step);
    cx.tr.remove_stored_mark(kind);
    true
}

pub(super) fn unset_all_marks(cx: &mut Cx) -> bool {
    let selection = cx.selection();
    if selection.empty() {
        return true;
    }
    if cx.dispatch {
        for kind in MARK_ORDER {
            let step = cx
                .tr
                .remove_mark(selection.from(), selection.to(), MarkFilter::Kind(kind))
                .map(|_| ());
            cx.track(step);
        }
    }
    true
}

pub(super) fn extend_mark_range(cx: &mut Cx, kind: MarkKind, attrs: Option<&Attrs>) -> bool {
    if cx.dispatch {
        let doc = cx.doc();
        let selection = cx.selection();
        if let Some(start) = resolve(&doc, selection.from()) {
            if let Some((from, to)) = get_mark_range(&start, kind, attrs) {
                if from <= selection.from() && to >= selection.to() {
                    cx.tr.set_selection(Selection::text_unchecked(from, to));
                }
            }
        }
    }
    true
}

/// Whether `mark` is of `kind` and agrees with every attribute in `attrs`.
fn mark_matches(mark: &Mark, kind: MarkKind, attrs: &Attrs) -> bool {
    mark.kind == kind
        && attrs
            .iter()
            .all(|(key, value)| mark.attrs.get(key).unwrap_or(&Value::Null) == value)
}

/// TipTap's `getMarkRange`: the extent of the mark of `kind` (with `attrs`,
/// or the first such mark's attributes) around `pos`, within its parent.
pub(crate) fn get_mark_range(
    pos: &ResolvedPos,
    kind: MarkKind,
    attrs: Option<&Attrs>,
) -> Option<(usize, usize)> {
    let parent = pos.parent();
    let has_kind = |node: &Node| node.marks.iter().any(|m| m.kind == kind);
    let mut start = parent
        .child_after(pos.parent_offset)
        .filter(|(node, _, _)| has_kind(node));
    if start.is_none() {
        start = parent
            .child_before(pos.parent_offset)
            .filter(|(node, _, _)| has_kind(node));
    }
    let (node, index, offset) = start?;
    let attrs: Attrs = match attrs {
        Some(attrs) => attrs.clone(),
        None => node.marks.iter().find(|m| m.kind == kind)?.attrs.clone(),
    };
    node.marks.iter().find(|m| mark_matches(m, kind, &attrs))?;
    let mut start_index = index;
    let mut start_pos = pos.start(pos.depth()) + offset;
    let mut end_index = index + 1;
    let mut end_pos = start_pos + node.node_size();
    while start_index > 0
        && parent.content[start_index - 1]
            .marks
            .iter()
            .any(|m| mark_matches(m, kind, &attrs))
    {
        start_index -= 1;
        start_pos -= parent.content[start_index].node_size();
    }
    while end_index < parent.child_count()
        && parent.content[end_index]
            .marks
            .iter()
            .any(|m| mark_matches(m, kind, &attrs))
    {
        end_pos += parent.content[end_index].node_size();
        end_index += 1;
    }
    Some((start_pos, end_pos))
}
