//! Block commands: changing textblock types, wrapping and lifting, node
//! deletion, hard breaks, horizontal rules and attribute updates.

use super::active::is_node_active;
use super::base::{self, set_block_type};
use super::content::{insert_content_at, Content, InsertOptions};
use super::{resolve, AttrTarget, Cx};
use crate::model::{Attrs, Mark, Node, NodeKind};
use crate::state::Selection;
use crate::transform::lift_target;
use serde_json::{json, Value};
use std::sync::Arc;

fn merged(base: &Attrs, over: &Attrs) -> Attrs {
    let mut attrs = base.clone();
    for (key, value) in over {
        attrs.insert(key.clone(), value.clone());
    }
    attrs
}

/// The attributes of the anchor's parent when the selection stays inside
/// one parent: TipTap carries them over when changing a block's type.
fn attrs_to_copy(cx: &Cx) -> Attrs {
    let selection = cx.selection();
    let doc = cx.doc();
    match (
        resolve(&doc, selection.anchor),
        resolve(&doc, selection.head),
    ) {
        (Some(anchor), Some(head)) if anchor.same_parent(&head) => anchor.parent().attrs.clone(),
        _ => Attrs::new(),
    }
}

/// A copy of the context that never dispatches, for TipTap's `can` checks
/// made with the state rather than the transaction.
fn check(cx: &mut Cx, f: impl FnOnce(&mut Cx) -> bool) -> bool {
    let dispatch = cx.dispatch;
    cx.dispatch = false;
    let result = f(cx);
    cx.dispatch = dispatch;
    result
}

pub(super) fn set_node(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    let attrs = merged(&attrs_to_copy(cx), attrs);
    if !kind.is_textblock() {
        return false;
    }
    let first = check(cx, |cx| set_block_type(cx, kind, &attrs)) || clear_nodes(cx);
    let second = set_block_type(cx, kind, &attrs);
    first && second
}

pub(super) fn toggle_node(cx: &mut Cx, kind: NodeKind, toggle: NodeKind, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let active = is_node_active(&doc, &selection, Some(kind), attrs);
    let copied = attrs_to_copy(cx);
    if active {
        set_node(cx, toggle, &copied)
    } else {
        set_node(cx, kind, &merged(&copied, attrs))
    }
}

/// TipTap's `clearNodes`: turns the selected textblocks into paragraphs
/// and lifts them out of their wrappers.
pub(super) fn clear_nodes(cx: &mut Cx) -> bool {
    if !cx.dispatch {
        return true;
    }
    let doc = cx.doc();
    let selection = cx.selection();
    let mut nodes: Vec<(usize, usize, bool)> = Vec::new();
    doc.nodes_between(selection.from(), selection.to(), |node, pos, _, _| {
        if !node.is_text() {
            nodes.push((pos, node.node_size(), node.is_textblock()));
        }
        true
    });
    for (pos, size, is_textblock) in nodes {
        let tr_doc = cx.doc();
        let mapped_from = cx.tr.mapping.map(pos, 1);
        let mapped_to = cx.tr.mapping.map(pos + size, 1);
        let (Some(from), Some(to)) = (resolve(&tr_doc, mapped_from), resolve(&tr_doc, mapped_to))
        else {
            continue;
        };
        let Some(range) = from.block_range(&to) else {
            continue;
        };
        let target = lift_target(&range);
        if is_textblock {
            let default = from
                .parent()
                .content_match_at(from.index(from.depth()))
                .and_then(|m| m.default_type());
            let step = cx
                .tr
                .set_node_markup(range.start(), default, &Attrs::new(), None)
                .map(|_| ());
            cx.track(step);
        }
        if let Some(target) = target {
            let step = cx.tr.lift(&range, target).map(|_| ());
            cx.track(step);
        }
    }
    true
}

pub(super) fn wrap_in(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    base::wrap_in(cx, kind, attrs)
}

pub(super) fn toggle_wrap(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    if is_node_active(&doc, &selection, Some(kind), attrs) {
        lift(cx, kind, &Attrs::new())
    } else {
        wrap_in(cx, kind, attrs)
    }
}

/// TipTap's `lift`: only when a node of `kind` encloses the selection.
pub(super) fn lift(cx: &mut Cx, kind: NodeKind, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    if !is_node_active(&doc, &selection, Some(kind), attrs) {
        return false;
    }
    base::lift_selection(cx)
}

pub(super) fn delete_current_node(cx: &mut Cx) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let Some(anchor) = resolve(&doc, selection.anchor) else {
        return false;
    };
    let current = anchor.parent().clone();
    if current.content_size() > 0 {
        return false;
    }
    for depth in (1..=anchor.depth()).rev() {
        if anchor.node(depth).kind == current.kind {
            if cx.dispatch {
                if cx
                    .tr
                    .delete(anchor.before(depth), anchor.after(depth))
                    .is_err()
                {
                    return cx.fail();
                }
                cx.tr.scroll_into_view();
            }
            return true;
        }
    }
    false
}

pub(super) fn delete_node(cx: &mut Cx, kind: NodeKind) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let Some(anchor) = resolve(&doc, selection.anchor) else {
        return false;
    };
    for depth in (1..=anchor.depth()).rev() {
        if anchor.node(depth).kind == kind {
            if cx.dispatch {
                if cx
                    .tr
                    .delete(anchor.before(depth), anchor.after(depth))
                    .is_err()
                {
                    return cx.fail();
                }
                cx.tr.scroll_into_view();
            }
            return true;
        }
    }
    false
}

fn node_content(kind: NodeKind) -> Content {
    Content::Json(json!({ "type": kind.name() }))
}

pub(super) fn set_hard_break(cx: &mut Cx) -> bool {
    if base::exit_code(cx) {
        return true;
    }
    let doc = cx.doc();
    let selection = cx.selection();
    let stored = cx.tr.stored_marks().cloned();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    if from.parent().kind.is_isolating() {
        return false;
    }
    let marks: Option<Vec<Mark>> = match stored {
        Some(marks) => Some(marks),
        None if to.parent_offset > 0 => Some(from.marks()),
        None => None,
    };
    let selection = cx.selection();
    let inserted = insert_content_at(
        cx,
        selection.from(),
        selection.to(),
        &node_content(NodeKind::HardBreak),
        &InsertOptions::default(),
    );
    if cx.dispatch {
        if let Some(marks) = marks {
            let filtered = marks.into_iter().filter(base::is_splittable).collect();
            cx.tr.ensure_marks(filtered);
        }
    }
    inserted
}

/// TipTap's `canInsertNode`.
fn can_insert_node(cx: &Cx, kind: NodeKind) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let Some(from) = resolve(&doc, selection.from()) else {
        return false;
    };
    if selection.is_node() {
        let index = from.index(from.depth());
        return from.parent().can_replace_with(index, index + 1, kind, None);
    }
    (0..=from.depth()).rev().any(|depth| {
        from.node(depth)
            .content_match_at(from.index(depth))
            .and_then(|m| m.match_type(kind))
            .is_some()
    })
}

pub(super) fn set_horizontal_rule(cx: &mut Cx) -> bool {
    if !can_insert_node(cx, NodeKind::HorizontalRule) {
        return false;
    }
    let selection = cx.selection();
    let content = node_content(NodeKind::HorizontalRule);
    let inserted = if selection.is_node() {
        insert_content_at(
            cx,
            selection.to(),
            selection.to(),
            &content,
            &InsertOptions::default(),
        )
    } else {
        insert_content_at(
            cx,
            selection.from(),
            selection.to(),
            &content,
            &InsertOptions::default(),
        )
    };
    if cx.dispatch {
        let doc = cx.doc();
        let selection = cx.selection();
        if let Some(to) = resolve(&doc, selection.to()) {
            let pos_after = to.end(to.depth());
            match to.node_after() {
                Some(after) if after.is_textblock() => {
                    cx.tr.set_selection(Selection::cursor(to.pos + 1));
                }
                Some(after) if after.is_block() => {
                    if let Some(selection) = Selection::node(&doc, to.pos) {
                        cx.tr.set_selection(selection);
                    }
                }
                Some(_) => {
                    cx.tr.set_selection(Selection::cursor(to.pos));
                }
                None => {
                    let paragraph =
                        Arc::new(Node::create(NodeKind::Paragraph, &Attrs::new(), Vec::new()));
                    if cx.tr.insert(pos_after, vec![paragraph]).is_ok() {
                        cx.tr.set_selection(Selection::cursor(pos_after + 1));
                    }
                }
            }
        }
        cx.tr.scroll_into_view();
    }
    inserted
}

/// TipTap's `updateAttributes`: every node (or mark) of the target type in
/// the selection, plus the innermost one enclosing its start.
pub(super) fn update_attributes(cx: &mut Cx, target: AttrTarget, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let (from, to) = (selection.from(), selection.to());
    let node_kind = match target {
        AttrTarget::Node(kind) => Some(kind),
        AttrTarget::Mark(_) => None,
    };
    let mark_kind = match target {
        AttrTarget::Mark(kind) => Some(kind),
        AttrTarget::Node(_) => None,
    };
    let mut can_update = false;
    let mut last: Option<(usize, Arc<Node>)> = None;
    let mut trimmed = (from, to);
    let mut markups: Vec<(usize, Attrs)> = Vec::new();
    let mut marks: Vec<(usize, usize, Mark)> = Vec::new();
    if selection.empty() {
        doc.nodes_between(from, to, |node, pos, _, _| {
            if node_kind == Some(node.kind) {
                can_update = true;
                trimmed = (pos.max(from), (pos + node.node_size()).min(to));
                last = Some((pos, node.clone()));
            }
            true
        });
    } else {
        doc.nodes_between(from, to, |node, pos, _, _| {
            if pos < from && node_kind == Some(node.kind) {
                can_update = true;
                trimmed = (pos.max(from), (pos + node.node_size()).min(to));
                last = Some((pos, node.clone()));
            }
            if pos >= from && pos <= to {
                if node_kind == Some(node.kind) {
                    can_update = true;
                    markups.push((pos, merged(&node.attrs, attrs)));
                }
                if let Some(kind) = mark_kind {
                    for mark in node.marks.iter().filter(|m| m.kind == kind) {
                        can_update = true;
                        let range_from = pos.max(from);
                        let range_to = (pos + node.node_size()).min(to);
                        marks.push((
                            range_from,
                            range_to,
                            Mark::new(kind, &merged(&mark.attrs, attrs)),
                        ));
                    }
                }
            }
            true
        });
    }
    if cx.dispatch {
        for (pos, attrs) in markups {
            let step = cx.tr.set_node_markup(pos, None, &attrs, None).map(|_| ());
            cx.track(step);
        }
        for (from, to, mark) in marks {
            let step = cx.tr.add_mark(from, to, &mark).map(|_| ());
            cx.track(step);
        }
    }
    if let Some((pos, node)) = last {
        if cx.dispatch {
            let step = cx
                .tr
                .set_node_markup(pos, None, &merged(&node.attrs, attrs), None)
                .map(|_| ());
            cx.track(step);
        }
        if let Some(kind) = mark_kind {
            for mark in node.marks.iter().filter(|m| m.kind == kind) {
                if cx.dispatch {
                    let step = cx
                        .tr
                        .add_mark(
                            trimmed.0,
                            trimmed.1,
                            &Mark::new(kind, &merged(&mark.attrs, attrs)),
                        )
                        .map(|_| ());
                    cx.track(step);
                }
            }
        }
    }
    can_update
}

#[allow(dead_code)]
fn attr(value: &Attrs, key: &str) -> Option<Value> {
    value.get(key).cloned()
}
