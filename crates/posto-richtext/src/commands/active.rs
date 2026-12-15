//! Which marks and blocks are active at the selection, for the toolbar
//! (TipTap's `isActive` and `getAttributes`).

use super::resolve;
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use crate::state::{EditorState, Selection};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

/// TipTap's `objectIncludes` (non-strict): every attribute in `wanted`
/// equals the one in `actual`.
fn includes(actual: &Attrs, wanted: &Attrs) -> bool {
    wanted
        .iter()
        .all(|(key, value)| actual.get(key).unwrap_or(&Value::Null) == value)
}

/// TipTap's `isMarkActive`. With a range selection, the mark must cover all
/// of it (text in excluding marks counts as covered).
pub fn is_mark_active(
    doc: &Arc<Node>,
    selection: &Selection,
    stored: Option<&[Mark]>,
    kind: Option<MarkKind>,
    attrs: &Attrs,
) -> bool {
    let matches_kind = |mark: &Mark| kind.is_none_or(|k| mark.kind == k);
    if selection.empty() {
        let marks: Vec<Mark> = match stored {
            Some(marks) => marks.to_vec(),
            None => resolve(doc, selection.from())
                .map(|p| p.marks())
                .unwrap_or_default(),
        };
        return marks
            .iter()
            .any(|m| matches_kind(m) && includes(&m.attrs, attrs));
    }
    let (from, to) = (selection.from(), selection.to());
    let mut selection_range = 0;
    let mut mark_ranges: Vec<(Mark, usize)> = Vec::new();
    doc.nodes_between(from, to, |node, pos, _, _| {
        if let Some(kind) = kind {
            if node.inline_content() && !node.kind.allows_mark(kind) {
                return false;
            }
        }
        if !node.is_text() && node.marks.is_empty() {
            return true;
        }
        let relative_from = from.max(pos);
        let relative_to = to.min(pos + node.node_size());
        let range = relative_to.saturating_sub(relative_from);
        selection_range += range;
        for mark in &node.marks {
            mark_ranges.push((mark.clone(), range));
        }
        true
    });
    if selection_range == 0 {
        return false;
    }
    let matched: usize = mark_ranges
        .iter()
        .filter(|(mark, _)| matches_kind(mark) && includes(&mark.attrs, attrs))
        .map(|(_, range)| range)
        .sum();
    let excluded: usize = mark_ranges
        .iter()
        .filter(|(mark, _)| match kind {
            None => true,
            Some(kind) => mark.kind != kind && mark.kind.excludes(kind),
        })
        .map(|(_, range)| range)
        .sum();
    let range = if matched > 0 {
        matched + excluded
    } else {
        matched
    };
    range >= selection_range
}

/// TipTap's `isNodeActive`: with a caret, any enclosing node of `kind`; with
/// a range, nodes of `kind` must span all of it.
pub fn is_node_active(
    doc: &Arc<Node>,
    selection: &Selection,
    kind: Option<NodeKind>,
    attrs: &Attrs,
) -> bool {
    let (from, to) = (selection.from(), selection.to());
    let mut matched = Vec::new();
    doc.nodes_between(from, to, |node, pos, _, _| {
        if node.is_text() {
            return true;
        }
        if kind.is_none_or(|k| node.kind == k) && includes(&node.attrs, attrs) {
            let relative_from = from.max(pos);
            let relative_to = to.min(pos + node.node_size());
            matched.push(relative_to.saturating_sub(relative_from));
        }
        true
    });
    if selection.empty() {
        return !matched.is_empty();
    }
    matched.iter().sum::<usize>() >= to - from
}

/// TipTap's `getMarkAttributes`: the first mark of `kind` at the caret
/// (stored marks first) or anywhere in the range.
pub fn get_mark_attributes(
    doc: &Arc<Node>,
    selection: &Selection,
    stored: Option<&[Mark]>,
    kind: MarkKind,
) -> Attrs {
    let mut marks: Vec<Mark> = Vec::new();
    if selection.empty() {
        if let Some(stored) = stored {
            marks.extend(stored.iter().cloned());
        }
        if let Some(head) = resolve(doc, selection.head) {
            marks.extend(head.marks());
        }
    } else {
        doc.nodes_between(selection.from(), selection.to(), |node, _, _, _| {
            marks.extend(node.marks.iter().cloned());
            true
        });
    }
    marks
        .into_iter()
        .find(|m| m.kind == kind)
        .map(|m| m.attrs)
        .unwrap_or_default()
}

/// TipTap's `getNodeAttributes`: the innermost (last visited) node of
/// `kind` in the selection.
pub fn get_node_attributes(doc: &Arc<Node>, selection: &Selection, kind: NodeKind) -> Attrs {
    let mut found: Option<Attrs> = None;
    doc.nodes_between(selection.from(), selection.to(), |node, _, _, _| {
        if node.kind == kind {
            found = Some(node.attrs.clone());
        }
        true
    });
    found.unwrap_or_default()
}

/// The toolbar's view of the selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveState {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// The link at the selection, for the link editor.
    pub link_href: Option<String>,
    pub paragraph: bool,
    /// The heading level, when the selection is in a heading.
    pub heading: Option<u8>,
    pub blockquote: bool,
    pub bullet_list: bool,
    pub ordered_list: bool,
    pub code_block: bool,
}

pub fn active_state(state: &EditorState) -> ActiveState {
    let doc = &state.doc;
    let selection = &state.selection;
    let stored = state.stored_marks.as_deref();
    let none = Attrs::new();
    let mark = |kind| is_mark_active(doc, selection, stored, Some(kind), &none);
    let node = |kind| is_node_active(doc, selection, Some(kind), &none);
    let mut heading = None;
    for level in 1..=6u8 {
        let mut attrs = Attrs::new();
        attrs.insert("level".into(), Value::from(level));
        if is_node_active(doc, selection, Some(NodeKind::Heading), &attrs) {
            heading = Some(level);
        }
    }
    let link_href = get_mark_attributes(doc, selection, stored, MarkKind::Link)
        .get("href")
        .and_then(Value::as_str)
        .map(str::to_string);
    ActiveState {
        bold: mark(MarkKind::Bold),
        italic: mark(MarkKind::Italic),
        strike: mark(MarkKind::Strike),
        code: mark(MarkKind::Code),
        link: mark(MarkKind::Link),
        link_href,
        paragraph: node(NodeKind::Paragraph),
        heading,
        blockquote: node(NodeKind::Blockquote),
        bullet_list: node(NodeKind::BulletList),
        ordered_list: node(NodeKind::OrderedList),
        code_block: node(NodeKind::CodeBlock),
    }
}
