//! TipTap's input rule builders (`@tiptap/core/src/inputRules/`): what a rule
//! does once its finder matched.
//!
//! Handlers see the state from before the rule, as TipTap's chainable state
//! does until the transaction is first touched. Positions in the match are
//! counted as if the typed text were already in the document, so handlers
//! mix match offsets with document positions exactly as TipTap does.

use super::rule::{Finder, Handler, InputRule, RuleMatch};
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind, ResolvedPos};
use crate::transform::{can_join, find_wrapping};
use std::sync::Arc;

/// Attributes a rule computes from its match. `None` is TipTap's `false` or
/// `null`, which makes a mark rule decline.
pub type GetAttributes = Box<dyn Fn(&RuleMatch) -> Option<Attrs>>;

/// Decides whether a wrapped block joins the same kind of node above it.
pub type JoinPredicate = Box<dyn Fn(&RuleMatch, &Node) -> bool>;

fn no_attributes() -> GetAttributes {
    Box::new(|_| Some(Attrs::new()))
}

/// `markInputRule`: marks the last capture group and deletes the
/// delimiters around it.
pub fn mark_input_rule(
    find: Finder,
    kind: MarkKind,
    get_attributes: Option<GetAttributes>,
) -> InputRule {
    let get_attributes = get_attributes.unwrap_or_else(no_attributes);
    let handler: Handler = Box::new(move |state, tr, range, matched| {
        let attributes = get_attributes(matched)?;
        let capture = matched
            .groups
            .last()
            .and_then(|group| group.as_deref())
            .unwrap_or("");
        if capture.is_empty() {
            return Some(());
        }
        let full = matched.full();
        let start_spaces = full.find(|c: char| !super::finders::js_is_space(c))?;
        let text_start = range.from + full.find(capture)?;
        let text_end = text_start + capture.len();

        // A mark that excludes this one (code excludes everything) reaching
        // into the marked text blocks the rule.
        let excluded = marks_between(range.from, range.to, &state.doc)
            .into_iter()
            .any(|(mark, _, to)| mark.kind.excludes(kind) && mark.kind != kind && to > text_start);
        if excluded {
            return None;
        }

        if text_end < range.to {
            tr.delete(text_end, range.to).ok()?;
        }
        if text_start > range.from {
            tr.delete(range.from + start_spaces, text_start).ok()?;
        }
        let mark_end = range.from + start_spaces + capture.len();
        tr.add_mark(
            range.from + start_spaces,
            mark_end,
            &Mark::new(kind, &attributes),
        )
        .ok()?;
        tr.remove_stored_mark(kind);
        Some(())
    });
    InputRule {
        find,
        handler,
        undoable: true,
    }
}

/// `nodeInputRule`: replaces the match with a node. With a first capture
/// group only that group is replaced, after inserting the character that
/// completed the match; otherwise the matched text goes and the node is
/// inserted at its start (before the textblock, for block nodes).
pub fn node_input_rule(
    find: Finder,
    kind: NodeKind,
    get_attributes: Option<GetAttributes>,
) -> InputRule {
    let get_attributes = get_attributes.unwrap_or_else(no_attributes);
    let handler: Handler = Box::new(move |_state, tr, range, matched| {
        let attributes = get_attributes(matched).unwrap_or_default();
        let start = range.from;
        let mut end = range.to;
        let node = Arc::new(Node::create(kind, &attributes, Vec::new()));
        let full = matched.full();
        if let Some(group) = matched.truthy(1) {
            let offset = full.rfind(group)?;
            let mut match_start = start + offset;
            if match_start > end {
                match_start = end;
            } else {
                end = match_start + group.len();
            }
            let last = full.chars().next_back()?;
            let at = start + full.len() - last.len_utf8();
            let mut buf = [0u8; 4];
            tr.insert_text(last.encode_utf8(&mut buf), Some((at, at)))
                .ok()?;
            tr.replace_with(match_start, end, vec![node]).ok()?;
        } else if !full.is_empty() {
            let insertion_start = if kind.is_inline() {
                start
            } else {
                start.checked_sub(1)?
            };
            tr.insert(insertion_start, vec![node]).ok()?;
            let from = tr.mapping.map(start, 1);
            let to = tr.mapping.map(end, 1);
            tr.delete(from, to).ok()?;
        }
        tr.scroll_into_view();
        Some(())
    });
    InputRule {
        find,
        handler,
        undoable: true,
    }
}

/// `textblockTypeInputRule`: deletes the match and turns the textblock into
/// `kind`, where the parent allows it.
pub fn textblock_type_input_rule(
    find: Finder,
    kind: NodeKind,
    get_attributes: Option<GetAttributes>,
) -> InputRule {
    let get_attributes = get_attributes.unwrap_or_else(no_attributes);
    let handler: Handler = Box::new(move |state, tr, range, matched| {
        let start = state.doc.resolve(range.from).ok()?;
        let attributes = get_attributes(matched).unwrap_or_default();
        let depth = start.depth().checked_sub(1)?;
        if !start.node(depth).can_replace_with(
            start.index(depth),
            start.index_after(depth),
            kind,
            None,
        ) {
            return None;
        }
        tr.delete(range.from, range.to).ok()?;
        tr.set_block_type(range.from, range.from, kind, &|_| attributes.clone())
            .ok()?;
        Some(())
    });
    InputRule {
        find,
        handler,
        undoable: true,
    }
}

/// `wrappingInputRule`: deletes the match and wraps the textblock in `kind`,
/// joining it with a node of the same kind right above when that is
/// possible and `join_predicate` (if any) agrees. The editor never turns on
/// `keepMarks` or `keepAttributes`, so they are not ported.
pub fn wrapping_input_rule(
    find: Finder,
    kind: NodeKind,
    get_attributes: Option<GetAttributes>,
    join_predicate: Option<JoinPredicate>,
) -> InputRule {
    let get_attributes = get_attributes.unwrap_or_else(no_attributes);
    let handler: Handler = Box::new(move |_state, tr, range, matched| {
        let attributes = get_attributes(matched).unwrap_or_default();
        tr.delete(range.from, range.to).ok()?;
        let doc = tr.doc().clone();
        let start = doc.resolve(range.from).ok()?;
        let block_range = start.block_range(&start)?;
        let wrapping = find_wrapping(&block_range, kind, &attributes)?;
        tr.wrap(&block_range, &wrapping).ok()?;

        let join_at = range.from.checked_sub(1)?;
        let doc = tr.doc().clone();
        let before = doc.resolve(join_at).ok().and_then(|pos| pos.node_before());
        if let Some(before) = before {
            let agreed = join_predicate
                .as_ref()
                .is_none_or(|predicate| predicate(matched, before.as_ref()));
            if before.kind == kind && can_join(&doc, join_at) && agreed {
                tr.join(join_at, 1).ok()?;
            }
        }
        Some(())
    });
    InputRule {
        find,
        handler,
        undoable: true,
    }
}

/// `textInputRule`: replaces the match (or, with a capture group, the group
/// and what follows it) with fixed text. No configured extension uses it;
/// it is here so custom rules can.
pub fn text_input_rule(find: Finder, replace: &'static str) -> InputRule {
    let handler: Handler = Box::new(move |_state, tr, range, matched| {
        let mut insert = replace.to_string();
        let mut start = range.from;
        let end = range.to;
        let full = matched.full();
        if let Some(group) = matched.truthy(1) {
            let offset = full.rfind(group)?;
            insert.push_str(&full[offset + group.len()..]);
            start += offset;
            if start > end {
                let cut_off = start - end;
                let prefix = full.get(offset.checked_sub(cut_off)?..offset)?;
                insert = format!("{prefix}{insert}");
                start = end;
            }
        }
        tr.insert_text(&insert, Some((start, end))).ok()?;
        Some(())
    });
    InputRule {
        find,
        handler,
        undoable: true,
    }
}

/// `getMarksBetween`: every mark in `from..to` with the span of the node
/// carrying it, or for an empty range, the marks at `from` with their full
/// extent.
fn marks_between(from: usize, to: usize, doc: &Arc<Node>) -> Vec<(Mark, usize, usize)> {
    let mut marks = Vec::new();
    if from == to {
        let Ok(pos) = doc.resolve(from) else {
            return marks;
        };
        for mark in pos.marks() {
            if let Some((start, end)) = mark_range(&pos, mark.kind) {
                marks.push((mark, start, end));
            }
        }
    } else {
        doc.nodes_between(from, to, |node, pos, _, _| {
            for mark in &node.marks {
                marks.push((mark.clone(), pos, pos + node.node_size()));
            }
            true
        });
    }
    marks
}

/// `getMarkRange` without attributes: the extent of the first `kind` mark
/// touching `pos`, over neighbours carrying the same mark.
fn mark_range(pos: &ResolvedPos, kind: MarkKind) -> Option<(usize, usize)> {
    let parent = pos.parent();
    let has_kind = |node: &Node| node.marks.iter().any(|mark| mark.kind == kind);
    let (node, index, offset) = parent
        .child_after(pos.parent_offset)
        .filter(|(node, _, _)| has_kind(node))
        .or_else(|| parent.child_before(pos.parent_offset))
        .filter(|(node, _, _)| has_kind(node))?;
    let mark = node.marks.iter().find(|mark| mark.kind == kind)?.clone();
    let mut start_index = index;
    let mut start_pos = pos.start(pos.depth()) + offset;
    let mut end_index = start_index + 1;
    let mut end_pos = start_pos + node.node_size();
    while start_index > 0 && mark.is_in_set(&parent.child(start_index - 1).marks) {
        start_index -= 1;
        start_pos -= parent.child(start_index).node_size();
    }
    while end_index < parent.child_count() && mark.is_in_set(&parent.child(end_index).marks) {
        end_pos += parent.child(end_index).node_size();
        end_index += 1;
    }
    Some((start_pos, end_pos))
}
