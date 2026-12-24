//! List commands: TipTap's toggleList and splitListItem, and
//! prosemirror-schema-list's wrapInList, liftListItem and sinkListItem.

use super::active::is_node_active;
use super::base::is_splittable;
use super::blocks::clear_nodes;
use super::{resolve, Cx};
use crate::model::content::{create_and_fill, valid_content};
use crate::model::{Attrs, Fragment, Mark, Node, NodeKind, NodeRange, ResolvedPos, Slice};
use crate::state::Selection;
use crate::transform::{can_join, can_split, find_wrapping_with_inner, lift_target, Step, Wrapper};
use serde_json::Value;
use std::sync::Arc;

/// ProseMirror's `$pos.before(depth)`, which yields nothing (rather than
/// failing) when `depth` is deeper than one past the position's own.
fn before_at(pos: &ResolvedPos, depth: usize) -> Option<usize> {
    if depth == 0 || depth > pos.depth() + 1 {
        None
    } else if depth == pos.depth() + 1 {
        Some(pos.pos)
    } else {
        Some(pos.before(depth))
    }
}

struct ParentNode {
    pos: usize,
    start: usize,
    depth: usize,
    node: Arc<Node>,
}

/// TipTap's `findParentNodeClosestToPos`.
fn find_parent(pos: &ResolvedPos, pred: impl Fn(&Node) -> bool) -> Option<ParentNode> {
    (1..=pos.depth()).rev().find_map(|depth| {
        let node = pos.node(depth);
        pred(node).then(|| ParentNode {
            pos: pos.before(depth),
            start: pos.start(depth),
            depth,
            node: node.clone(),
        })
    })
}

fn list_type_attr(node: &Node) -> Option<String> {
    match node.attrs.get("type").and_then(Value::as_str) {
        None | Some("") | Some("1") => None,
        Some(other) => Some(other.to_string()),
    }
}

fn join_list_backwards(cx: &mut Cx, list_kind: NodeKind) {
    let doc = cx.doc();
    let selection = cx.selection();
    let Some(from) = resolve(&doc, selection.from()) else {
        return;
    };
    let Some(list) = find_parent(&from, |n| n.kind == list_kind) else {
        return;
    };
    let Some(probe) = resolve(&doc, list.pos.saturating_sub(1)) else {
        return;
    };
    let Some(before) = before_at(&probe, list.depth) else {
        return;
    };
    let node_before = doc.node_at(before);
    let can = node_before.is_some_and(|n| n.kind == list.node.kind) && can_join(&doc, list.pos);
    if !can || node_before.map(|n| list_type_attr(n)) != Some(list_type_attr(&list.node)) {
        return;
    }
    let step = cx.tr.join(list.pos, 1).map(|_| ());
    cx.track(step);
}

fn join_list_forwards(cx: &mut Cx, list_kind: NodeKind) {
    let doc = cx.doc();
    let selection = cx.selection();
    let Some(from) = resolve(&doc, selection.from()) else {
        return;
    };
    let Some(list) = find_parent(&from, |n| n.kind == list_kind) else {
        return;
    };
    let Some(inside) = resolve(&doc, list.start) else {
        return;
    };
    let after = inside.after(list.depth);
    let node_after = doc.node_at(after);
    let can = node_after.is_some_and(|n| n.kind == list.node.kind) && can_join(&doc, after);
    if !can || node_after.map(|n| list_type_attr(n)) != Some(list_type_attr(&list.node)) {
        return;
    }
    let step = cx.tr.join(after, 1).map(|_| ());
    cx.track(step);
}

pub(super) fn toggle_list(
    cx: &mut Cx,
    list_kind: NodeKind,
    item_kind: NodeKind,
    keep_marks: bool,
    attrs: &Attrs,
) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let stored = cx.tr.stored_marks().cloned();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    let Some(range) = from.block_range(&to) else {
        return false;
    };
    let marks: Option<Vec<Mark>> = match stored {
        Some(marks) => Some(marks),
        None if to.parent_offset > 0 => Some(from.marks()),
        None => None,
    };
    let parent_list = find_parent(&from, |n| n.kind.is_list());
    let is_all = selection.from() == 0 && selection.to() == doc.content_size();
    let all_selection_list = match doc.content.as_slice() {
        [only] if is_all && only.kind.is_list() => Some(ParentNode {
            pos: 0,
            start: 1,
            depth: 0,
            node: only.clone(),
        }),
        _ => None,
    };
    let inside_list = parent_list
        .as_ref()
        .is_some_and(|list| range.depth >= 1 && range.depth <= list.depth + 1);
    let whole_doc = all_selection_list.is_some();
    let current = parent_list.or(all_selection_list);
    if inside_list || whole_doc {
        if let Some(current) = current {
            if current.node.kind == list_kind {
                if is_all && whole_doc {
                    let doc = cx.doc();
                    let first_size = doc.first_child().map(|n| n.node_size());
                    let selected = match first_size {
                        Some(size) => {
                            let start = resolve(&doc, 1);
                            let end = resolve(&doc, size - 1);
                            match (start, end) {
                                (Some(start), Some(end)) => {
                                    cx.tr.set_selection(Selection::between(
                                        &doc, &start, &end, None,
                                    ));
                                    true
                                }
                                _ => false,
                            }
                        }
                        None => false,
                    };
                    let lifted = lift_list_item_kind(cx, item_kind);
                    return selected && lifted;
                }
                return lift_list_item_kind(cx, item_kind);
            }
            if current.node.kind.is_list() && valid_content(list_kind, &current.node.content) {
                let step = cx
                    .tr
                    .set_node_markup(current.pos, Some(list_kind), &Attrs::new(), None)
                    .map(|_| ());
                cx.track(step);
                join_list_backwards(cx, list_kind);
                join_list_forwards(cx, list_kind);
                return true;
            }
        }
    }
    if keep_marks && cx.dispatch {
        if let Some(marks) = &marks {
            let filtered = marks.iter().filter(|m| is_splittable(m)).cloned().collect();
            cx.tr.ensure_marks(filtered);
        }
    }
    let can_wrap = {
        let dispatch = cx.dispatch;
        cx.dispatch = false;
        let result = wrap_in_list(cx, list_kind, attrs);
        cx.dispatch = dispatch;
        result
    };
    let first = can_wrap || clear_nodes(cx);
    let wrapped = wrap_in_list(cx, list_kind, attrs);
    join_list_backwards(cx, list_kind);
    join_list_forwards(cx, list_kind);
    first && wrapped
}

pub(super) fn wrap_in_list(cx: &mut Cx, list_kind: NodeKind, attrs: &Attrs) -> bool {
    let doc = cx.doc();
    let selection = cx.selection();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    let Some(range) = from.block_range(&to) else {
        return false;
    };
    let Some((range, outer, wrappers, join_before)) =
        wrap_range_in_list(&doc, range, list_kind, attrs)
    else {
        return false;
    };
    let _ = outer;
    if cx.dispatch {
        if do_wrap_in_list(cx, &range, &wrappers, join_before, list_kind).is_none() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// prosemirror-schema-list's `wrapRangeInList`, split into finding the
/// wrapping and applying it.
fn wrap_range_in_list(
    doc: &Arc<Node>,
    range: NodeRange,
    list_kind: NodeKind,
    attrs: &Attrs,
) -> Option<(NodeRange, NodeRange, Vec<Wrapper>, bool)> {
    let mut join_before = false;
    let mut outer = range.clone();
    let mut range = range;
    if range.depth >= 2
        && crate::model::content::compatible_content(
            range.from.node(range.depth - 1).kind,
            list_kind,
        )
        && range.start_index() == 0
    {
        if range.from.index(range.depth - 1) == 0 {
            return None;
        }
        let insert = resolve(doc, range.start() - 2)?;
        outer = NodeRange {
            from: insert.clone(),
            to: insert,
            depth: range.depth,
        };
        if range.end_index() < range.parent().child_count() {
            let end = resolve(doc, range.to.end(range.depth))?;
            range = NodeRange {
                from: range.from.clone(),
                to: end,
                depth: range.depth,
            };
        }
        join_before = true;
    }
    let wrappers = find_wrapping_with_inner(&outer, list_kind, attrs, &range)?;
    Some((range, outer, wrappers, join_before))
}

fn do_wrap_in_list(
    cx: &mut Cx,
    range: &NodeRange,
    wrappers: &[Wrapper],
    join_before: bool,
    list_kind: NodeKind,
) -> Option<()> {
    let mut content: Fragment = Vec::new();
    for wrapper in wrappers.iter().rev() {
        content = vec![Arc::new(Node::create(
            wrapper.kind,
            &wrapper.attrs,
            content,
        ))];
    }
    let shift = if join_before { 2 } else { 0 };
    cx.tr
        .step(Step::ReplaceAround {
            from: range.start() - shift,
            to: range.end(),
            gap_from: range.start(),
            gap_to: range.end(),
            slice: Slice::new(content, 0, 0),
            insert: wrappers.len(),
            structure: true,
        })
        .ok()?;
    let found = wrappers
        .iter()
        .rposition(|w| w.kind == list_kind)
        .map_or(0, |index| index + 1);
    let split_depth = wrappers.len() - found;
    let mut split_pos = range.start() + wrappers.len() - shift;
    let parent = range.parent().clone();
    for (offset, index) in (range.start_index()..range.end_index()).enumerate() {
        if offset > 0 && can_split(&cx.doc(), split_pos, split_depth, &[]) {
            cx.tr.split(split_pos, split_depth, &[]).ok()?;
            split_pos += 2 * split_depth;
        }
        split_pos += parent.content[index].node_size();
    }
    Some(())
}

fn item_range(cx: &Cx, item_kind: NodeKind) -> Option<(ResolvedPos, NodeRange)> {
    let doc = cx.doc();
    let selection = cx.selection();
    let from = resolve(&doc, selection.from())?;
    let to = resolve(&doc, selection.to())?;
    let range = from.block_range_where(&to, |node| {
        node.first_child().is_some_and(|c| c.kind == item_kind)
    })?;
    Some((from, range))
}

pub(super) fn lift_list_item(cx: &mut Cx) -> bool {
    lift_list_item_kind(cx, NodeKind::ListItem)
}

fn lift_list_item_kind(cx: &mut Cx, item_kind: NodeKind) -> bool {
    let Some((from, range)) = item_range(cx, item_kind) else {
        return false;
    };
    if !cx.dispatch {
        return true;
    }
    if range.depth >= 1 && from.node(range.depth - 1).kind == item_kind {
        lift_to_outer_list(cx, item_kind, range)
    } else {
        lift_out_of_list(cx, range)
    }
}

fn lift_to_outer_list(cx: &mut Cx, item_kind: NodeKind, range: NodeRange) -> bool {
    let end = range.end();
    let end_of_list = range.to.end(range.depth);
    let mut range = range;
    if end < end_of_list {
        let inner = Arc::new(range.parent().copy(Vec::new()));
        let item = Arc::new(Node::create(item_kind, &Attrs::new(), vec![inner]));
        let step = Step::ReplaceAround {
            from: end - 1,
            to: end_of_list,
            gap_from: end,
            gap_to: end_of_list,
            slice: Slice::new(vec![item], 1, 0),
            insert: 1,
            structure: true,
        };
        if cx.tr.step(step).is_err() {
            return cx.fail();
        }
        let doc = cx.doc();
        let (Some(start), Some(stop)) = (resolve(&doc, range.from.pos), resolve(&doc, end_of_list))
        else {
            return false;
        };
        range = NodeRange {
            from: start,
            to: stop,
            depth: range.depth,
        };
    }
    let Some(target) = lift_target(&range) else {
        return false;
    };
    if cx.tr.lift(&range, target).is_err() {
        return cx.fail();
    }
    let doc = cx.doc();
    let after_pos = cx.tr.mapping.map(end, -1).saturating_sub(1);
    if let Some(after) = resolve(&doc, after_pos) {
        let same = match (after.node_before(), after.node_after()) {
            (Some(a), Some(b)) => a.kind == b.kind,
            _ => false,
        };
        if can_join(&doc, after.pos) && same {
            let step = cx.tr.join(after.pos, 1).map(|_| ());
            cx.track(step);
        }
    }
    cx.tr.scroll_into_view();
    true
}

fn lift_out_of_list(cx: &mut Cx, range: NodeRange) -> bool {
    let list = range.parent().clone();
    let mut pos = range.end();
    let mut index = range.end_index();
    while index > range.start_index() + 1 {
        index -= 1;
        pos -= list.content[index].node_size();
        if cx.tr.delete(pos - 1, pos + 1).is_err() {
            return cx.fail();
        }
    }
    let doc = cx.doc();
    let Some(start) = resolve(&doc, range.start()) else {
        return false;
    };
    let Some(item) = start.node_after() else {
        return false;
    };
    if cx.tr.mapping.map(range.end(), 1) != range.start() + item.node_size() {
        return false;
    }
    let at_start = range.start_index() == 0;
    let at_end = range.end_index() == list.child_count();
    if start.depth() == 0 {
        return false;
    }
    let parent = start.node(start.depth() - 1);
    let index_before = start.index(start.depth() - 1);
    let mut replacement: Fragment = item.content.clone();
    if !at_end {
        replacement.push(list.clone());
    }
    let replace_from = index_before + if at_start { 0 } else { 1 };
    if !parent.can_replace(replace_from, index_before + 1, &replacement) {
        return false;
    }
    let start_pos = start.pos;
    let end_pos = start_pos + item.node_size();
    let mut slice_content: Fragment = Vec::new();
    if !at_start {
        slice_content.push(Arc::new(list.copy(Vec::new())));
    }
    if !at_end {
        slice_content.push(Arc::new(list.copy(Vec::new())));
    }
    let step = Step::ReplaceAround {
        from: start_pos - usize::from(at_start),
        to: end_pos + usize::from(at_end),
        gap_from: start_pos + 1,
        gap_to: end_pos - 1,
        slice: Slice::new(slice_content, usize::from(!at_start), usize::from(!at_end)),
        insert: usize::from(!at_start),
        structure: true,
    };
    if cx.tr.step(step).is_err() {
        return cx.fail();
    }
    cx.tr.scroll_into_view();
    true
}

pub(super) fn sink_list_item(cx: &mut Cx) -> bool {
    let item_kind = NodeKind::ListItem;
    let Some((_, range)) = item_range(cx, item_kind) else {
        return false;
    };
    let start_index = range.start_index();
    if start_index == 0 {
        return false;
    }
    let parent = range.parent().clone();
    let node_before = parent.content[start_index - 1].clone();
    if node_before.kind != item_kind {
        return false;
    }
    if cx.dispatch {
        let nested_before = node_before
            .last_child()
            .is_some_and(|c| c.kind == parent.kind);
        let inner: Fragment = if nested_before {
            vec![Arc::new(Node::create(item_kind, &Attrs::new(), Vec::new()))]
        } else {
            Vec::new()
        };
        let list = Arc::new(Node::create(parent.kind, &Attrs::new(), inner));
        let item = Arc::new(Node::create(item_kind, &Attrs::new(), vec![list]));
        let open = if nested_before { 3 } else { 1 };
        let (before, after) = (range.start(), range.end());
        let step = Step::ReplaceAround {
            from: before - open,
            to: after,
            gap_from: before,
            gap_to: after,
            slice: Slice::new(vec![item], open, 0),
            insert: 1,
            structure: true,
        };
        if cx.tr.step(step).is_err() {
            return cx.fail();
        }
        cx.tr.scroll_into_view();
    }
    true
}

/// TipTap's `splitListItem`.
pub(super) fn split_list_item(cx: &mut Cx, override_attrs: &Attrs) -> bool {
    let item_kind = NodeKind::ListItem;
    let doc = cx.doc();
    let selection = cx.selection();
    let stored = cx.tr.stored_marks().cloned();
    let (Some(from), Some(to)) = (
        resolve(&doc, selection.from()),
        resolve(&doc, selection.to()),
    ) else {
        return false;
    };
    let selected_block = selection.selected_node(&doc).is_some_and(|n| n.is_block());
    if selected_block || from.depth() < 2 || !from.same_parent(&to) {
        return false;
    }
    let depth = from.depth();
    let grand_parent = from.node(depth - 1).clone();
    if grand_parent.kind != item_kind {
        return false;
    }
    let with_override = |attrs: &Attrs| {
        let mut attrs = attrs.clone();
        for (key, value) in override_attrs {
            attrs.insert(key.clone(), value.clone());
        }
        attrs
    };
    if from.parent().content_size() == 0
        && from.node(depth - 1).child_count() == from.index_after(depth - 1)
    {
        if depth == 2
            || depth < 3
            || from.node(depth - 3).kind != item_kind
            || from.index(depth - 2) != from.node(depth - 2).child_count() - 1
        {
            return false;
        }
        if cx.dispatch {
            let mut wrap: Fragment = Vec::new();
            let depth_before = if from.index(depth - 1) > 0 {
                1
            } else if from.index(depth - 2) > 0 {
                2
            } else {
                3
            };
            let mut d = depth - depth_before;
            loop {
                wrap = vec![Arc::new(from.node(d).copy(wrap))];
                if d == depth - 3 {
                    break;
                }
                d -= 1;
            }
            let depth_after = if from.index_after(depth - 1) < from.node(depth - 2).child_count() {
                1
            } else if from.index_after(depth - 2) < from.node(depth - 3).child_count() {
                2
            } else {
                3
            };
            let next_attrs = with_override(&from.parent().attrs);
            let next = create_and_fill(NodeKind::Paragraph, &next_attrs, Vec::new());
            let mut item_attrs = Attrs::new();
            if from.node(depth - 3).attrs.contains_key("checked") {
                item_attrs.insert("checked".into(), Value::Bool(false));
            }
            if let Some(item) = create_and_fill(item_kind, &item_attrs, next.into_iter().collect())
            {
                wrap.push(item);
            }
            let start = from.before(depth - (depth_before - 1));
            let end = from.after(depth - depth_after);
            if cx
                .tr
                .replace(start, end, Slice::new(wrap, 4 - depth_before, 0))
                .is_err()
            {
                return cx.fail();
            }
            let new_doc = cx.doc();
            let mut sel: Option<usize> = None;
            new_doc.nodes_between(start, new_doc.content_size(), |node, pos, _, _| {
                if sel.is_some() {
                    return false;
                }
                if node.is_textblock() && node.content_size() == 0 {
                    sel = Some(pos + 1);
                }
                true
            });
            if let Some(sel) = sel {
                if let Some(resolved) = resolve(&new_doc, sel) {
                    cx.tr.set_selection(Selection::near(&resolved, 1));
                }
            }
            cx.tr.scroll_into_view();
        }
        return true;
    }
    let next_type = if to.pos == from.end(depth) {
        grand_parent
            .content_match_at(0)
            .and_then(|m| m.default_type())
    } else {
        None
    };
    let mut new_type_attrs = with_override(&grand_parent.attrs);
    // A new task is still to do. At the start of one, the text moves on with
    // its checkbox and leaves the new task behind it.
    let at_start = to.parent_offset == 0 && from.index(depth - 1) == 0;
    let leaves_task = new_type_attrs.contains_key("checked") && at_start;
    if let Some(checked) = new_type_attrs.get_mut("checked").filter(|_| !at_start) {
        *checked = Value::Bool(false);
    }
    let new_next_attrs = with_override(&from.parent().attrs);
    if cx.tr.delete(from.pos, to.pos).is_err() {
        return cx.fail();
    }
    let types: Vec<Option<Wrapper>> = match next_type {
        Some(next) => vec![
            Some(Wrapper::with_attrs(item_kind, new_type_attrs)),
            Some(Wrapper::with_attrs(next, new_next_attrs)),
        ],
        None => vec![Some(Wrapper::with_attrs(item_kind, new_type_attrs))],
    };
    if !can_split(&cx.doc(), from.pos, 2, &[]) {
        return false;
    }
    if cx.dispatch {
        let marks: Option<Vec<Mark>> = match stored {
            Some(marks) => Some(marks),
            None if to.parent_offset > 0 => Some(from.marks()),
            None => None,
        };
        if cx.tr.split(from.pos, 2, &types).is_err() {
            return cx.fail();
        }
        if leaves_task {
            let item = from.before(depth - 1);
            if cx
                .tr
                .set_node_attribute(item, "checked", Value::Bool(false))
                .is_err()
            {
                return cx.fail();
            }
        }
        cx.tr.scroll_into_view();
        if let Some(marks) = marks {
            let filtered = marks.into_iter().filter(is_splittable).collect();
            cx.tr.ensure_marks(filtered);
        }
    }
    true
}

#[allow(dead_code)]
fn active_list(cx: &Cx, kind: NodeKind) -> bool {
    is_node_active(&cx.doc(), &cx.selection(), Some(kind), &Attrs::new())
}
