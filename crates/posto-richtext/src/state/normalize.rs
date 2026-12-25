//! Normalizers: what the editor's `appendTransaction` plugins did. Each one
//! looks at the transactions just applied and may append one more, which
//! lands in the same undo step (or none, for slot sync). They run in the
//! order TipTap ran its plugins.

use super::{EditorState, Transaction};
use crate::clipboard::PasteRuleGroup;
use crate::document::used_names;
use crate::markdown::{serialize, MarkdownOptions};
use crate::model::{Attrs, Node, NodeKind};
use crate::transform::Mappable;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Normalizer {
    /// An extension's paste rules: markdown and URLs in pasted text.
    PasteRule(PasteRuleGroup),
    /// Link's autolink: a URL followed by whitespace becomes a link.
    Autolink,
    /// Deleting a component's last use removes its import.
    MdxImportCleanup,
    /// Component cards grow and shed slot sections to match their schema.
    MdxSlotSync,
    /// Editing a card's content drops its verbatim source.
    MdxRawInvalidate,
    /// The document always ends with a paragraph.
    TrailingNode,
    /// Deleting everything resets the first block to a paragraph.
    ClearDocument,
}

impl Normalizer {
    /// The normalizers in TipTap's plugin order (extensions reversed, then
    /// sorted by priority), which decides who sees whose appended changes.
    pub fn ordered(mdx: bool) -> &'static [Normalizer] {
        use Normalizer::*;
        use PasteRuleGroup as P;
        const MDX: &[Normalizer] = &[
            PasteRule(P::Link),
            Autolink,
            MdxImportCleanup,
            MdxSlotSync,
            MdxRawInvalidate,
            PasteRule(P::HtmlInline),
            PasteRule(P::HtmlBlock),
            PasteRule(P::Image),
            PasteRule(P::BlockImage),
            TrailingNode,
            PasteRule(P::Strike),
            PasteRule(P::Italic),
            PasteRule(P::Code),
            PasteRule(P::Bold),
            ClearDocument,
        ];
        const MD: &[Normalizer] = &[
            PasteRule(P::Link),
            Autolink,
            PasteRule(P::HtmlInline),
            PasteRule(P::HtmlBlock),
            PasteRule(P::Image),
            PasteRule(P::BlockImage),
            TrailingNode,
            PasteRule(P::Strike),
            PasteRule(P::Italic),
            PasteRule(P::Code),
            PasteRule(P::Bold),
            ClearDocument,
        ];
        if mdx {
            MDX
        } else {
            MD
        }
    }

    pub fn append(
        self,
        trs: &[Transaction],
        old: &EditorState,
        new: &EditorState,
    ) -> Option<Transaction> {
        match self {
            Normalizer::PasteRule(group) => crate::clipboard::paste_rule(group, trs, old, new),
            Normalizer::Autolink => crate::clipboard::autolink(trs, old, new),
            Normalizer::MdxImportCleanup => import_cleanup(trs, old, new),
            Normalizer::MdxSlotSync => slot_sync(trs, new),
            Normalizer::MdxRawInvalidate => raw_invalidate(trs, new),
            Normalizer::TrailingNode => trailing_node(trs, new),
            Normalizer::ClearDocument => clear_document(trs, old, new),
        }
    }
}

pub(crate) fn needs_trailing_node(doc: &Node) -> bool {
    doc.last_child()
        .is_none_or(|last| last.kind != NodeKind::Paragraph)
}

fn trailing_node(trs: &[Transaction], state: &EditorState) -> Option<Transaction> {
    if trs.iter().any(|tr| tr.meta.skip_trailing_node) || !state.needs_trailing_node {
        return None;
    }
    let mut tr = state.tr();
    let end = state.doc.content_size();
    let paragraph = Arc::new(Node::create(NodeKind::Paragraph, &Attrs::new(), Vec::new()));
    tr.insert(end, vec![paragraph]).ok()?;
    Some(tr)
}

fn docs_differ(old: &EditorState, new: &EditorState) -> bool {
    !old.doc.eq_node(&new.doc)
}

fn clear_document(
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    if trs.iter().any(|tr| tr.meta.composition.is_some()) {
        return None;
    }
    let doc_changes = trs.iter().any(|tr| tr.doc_changed()) && docs_differ(old, new);
    if !doc_changes || trs.iter().any(|tr| tr.meta.prevent_clear_document) {
        return None;
    }
    let selection = old.selection;
    let all_from = super::Selection::at_start(&old.doc).from();
    let all_end = super::Selection::at_end(&old.doc).to();
    if selection.empty() || selection.from() != all_from || selection.to() != all_end {
        return None;
    }
    if !is_node_empty(&new.doc) {
        return None;
    }
    let mut tr = new.tr();
    crate::commands::clear_nodes_tr(&mut tr, new);
    if tr.steps.is_empty() {
        return None;
    }
    Some(tr)
}

/// TipTap's `isNodeEmpty` with default options.
pub(crate) fn is_node_empty(node: &Node) -> bool {
    if node.is_text() {
        return node.text_str().is_empty();
    }
    if node.is_atom() {
        return false;
    }
    node.content.iter().all(|child| is_node_empty(child))
}

/* --- MDX normalizers, ported from MdxNodes.tsx. ------------------------ */

fn raw_invalidate(trs: &[Transaction], state: &EditorState) -> Option<Transaction> {
    let mut positions: Vec<usize> = Vec::new();
    for (t_index, tr) in trs.iter().enumerate() {
        if !tr.doc_changed() || tr.meta.mdx_slot_sync || tr.meta.mdx_raw_invalidate {
            continue;
        }
        for (s_index, step) in tr.steps.iter().enumerate() {
            let mut step_positions = Vec::new();
            step.get_map().for_each(|_, _, new_from, new_to| {
                step_positions.push(new_from);
                step_positions.push(new_to);
            });
            // Attribute-only steps have no map ranges; use the node position
            // they carry so ancestor cards still refresh.
            if step_positions.is_empty() {
                if let crate::transform::Step::Attr { pos, .. } = step {
                    step_positions.push(pos + 1);
                }
            }
            for pos in step_positions {
                let mut mapped = pos;
                for later in &tr.steps[s_index + 1..] {
                    mapped = later.get_map().map(mapped, 1);
                }
                for later in &trs[t_index + 1..] {
                    mapped = later.mapping.map_pos(mapped, 1);
                }
                positions.push(mapped);
            }
        }
    }
    if positions.is_empty() {
        return None;
    }
    let mut tr = state.tr();
    let mut cleared: BTreeSet<usize> = BTreeSet::new();
    let size = state.doc.content_size();
    for pos in positions {
        let Ok(resolved) = state.doc.resolve(crate::model::text::clamp_position(
            &state.doc,
            pos.min(size),
        )) else {
            continue;
        };
        for depth in (1..=resolved.depth()).rev() {
            let node = resolved.node(depth);
            if node.kind != NodeKind::MdxComponent {
                continue;
            }
            let node_pos = resolved.before(depth);
            if node.attrs.get("raw").is_some_and(Value::is_string) && cleared.insert(node_pos) {
                tr.set_node_attribute(node_pos, "raw", Value::Null).ok()?;
            }
        }
    }
    if cleared.is_empty() {
        return None;
    }
    tr.meta.mdx_raw_invalidate = true;
    Some(tr)
}

fn slot_is_empty(slot: &Node) -> bool {
    slot.content
        .iter()
        .all(|child| child.kind == NodeKind::Paragraph && child.content_size() == 0)
}

enum SlotOp {
    Insert { pos: usize, slot: Option<String> },
    Delete { from: usize, to: usize },
}

fn slot_sync(trs: &[Transaction], state: &EditorState) -> Option<Transaction> {
    let relevant = trs
        .iter()
        .any(|tr| (tr.doc_changed() && !tr.meta.mdx_slot_sync) || tr.meta.mdx_schemas.is_some());
    if !relevant {
        return None;
    }
    let schemas = &state.config.component_schemas;
    if schemas.is_empty() {
        return None;
    }
    let mut ops: Vec<SlotOp> = Vec::new();
    state.doc.descendants(|node, pos, _, _| {
        if node.kind != NodeKind::MdxComponent {
            // Components only live in blocks; skip into textblocks.
            return !node.is_textblock();
        }
        let name = node.attrs.get("name").and_then(Value::as_str).unwrap_or("");
        let Some(schema) = schemas.get(name) else {
            return true;
        };
        let mut has_default = false;
        let mut present: BTreeSet<String> = BTreeSet::new();
        let mut child_pos = pos + 1;
        for child in &node.content {
            let slot = child.attrs.get("slot").and_then(Value::as_str);
            match slot {
                None => has_default = true,
                Some(name) => {
                    present.insert(name.to_string());
                }
            }
            let declared = match slot {
                None => schema.has_default_slot,
                Some(name) => schema.slots.iter().any(|s| s == name),
            };
            if !declared && slot_is_empty(child) {
                ops.push(SlotOp::Delete {
                    from: child_pos,
                    to: child_pos + child.node_size(),
                });
            }
            child_pos += child.node_size();
        }
        // The default section leads; named sections append at the end.
        if schema.has_default_slot && !has_default {
            ops.push(SlotOp::Insert {
                pos: pos + 1,
                slot: None,
            });
        }
        for name in &schema.slots {
            if !present.contains(name) {
                ops.push(SlotOp::Insert {
                    pos: pos + node.node_size() - 1,
                    slot: Some(name.clone()),
                });
            }
        }
        true
    });
    if ops.is_empty() {
        return None;
    }
    // Apply descending so earlier positions stay valid; on ties, delete
    // before inserting, and reverse the push order of same-position inserts
    // so named sections land in declared order.
    let mut keyed: Vec<(usize, usize, SlotOp)> = ops
        .into_iter()
        .enumerate()
        .map(|(order, op)| {
            let pos = match &op {
                SlotOp::Delete { from, .. } => *from,
                SlotOp::Insert { pos, .. } => *pos,
            };
            (pos, order, op)
        })
        .collect();
    keyed.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            let a_delete = matches!(a.2, SlotOp::Delete { .. });
            let b_delete = matches!(b.2, SlotOp::Delete { .. });
            if a_delete != b_delete {
                if a_delete {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            } else {
                b.1.cmp(&a.1)
            }
        })
    });
    let mut tr = state.tr();
    for (_, _, op) in keyed {
        match op {
            SlotOp::Delete { from, to } => {
                tr.delete(from, to).ok()?;
            }
            SlotOp::Insert { pos, slot } => {
                let mut attrs = Attrs::new();
                attrs.insert("slot".into(), slot.map_or(Value::Null, Value::String));
                let paragraph =
                    Arc::new(Node::create(NodeKind::Paragraph, &Attrs::new(), Vec::new()));
                let section = Arc::new(Node::create(NodeKind::MdxSlot, &attrs, vec![paragraph]));
                tr.insert(pos, vec![section]).ok()?;
            }
        }
    }
    // Empty sections don't change the serialized markdown, so they are
    // neither undoable steps nor a reason to drop a card's raw source.
    tr.meta.mdx_slot_sync = true;
    tr.meta.add_to_history = Some(false);
    Some(tr)
}

/// Component names referenced anywhere in the document: cards (and JSX in
/// their props source) and preserved raw JSX.
pub fn used_component_names(doc: &Node) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let scan = |text: &str, names: &mut BTreeSet<String>| {
        for name in jsx_tag_names(text) {
            names.insert(name);
        }
    };
    doc.descendants(|node, _, _, _| {
        match node.kind {
            NodeKind::MdxComponent => {
                if let Some(name) = node.attrs.get("name").and_then(Value::as_str) {
                    names.insert(name.to_string());
                }
                scan(
                    node.attrs
                        .get("propsSource")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    &mut names,
                );
            }
            NodeKind::MdxRawBlock | NodeKind::MdxRawInline => {
                scan(
                    node.attrs
                        .get("source")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    &mut names,
                );
            }
            _ => {}
        }
        !node.is_textblock()
            || node
                .content
                .iter()
                .any(|child| child.kind == NodeKind::MdxRawInline)
    });
    names
}

/// Names matching `/<([A-Z][\w.]*)[\s/>]/g`. The name run is greedy and
/// can't backtrack onto a terminator, so the longest run decides.
fn jsx_tag_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' && bytes.get(index + 1).is_some_and(u8::is_ascii_uppercase) {
            let start = index + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
            {
                end += 1;
            }
            let next = text[end..].chars().next();
            if next.is_some_and(|c| c == '/' || c == '>' || c.is_whitespace() || c == '\u{feff}') {
                names.push(text[start..end].to_string());
            }
            index = end;
        } else {
            index += 1;
        }
    }
    names
}

fn import_cleanup(
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    if !trs.iter().any(|tr| tr.doc_changed()) {
        return None;
    }
    let before = used_component_names(&old.doc);
    let after = used_component_names(&new.doc);
    let dropped: BTreeSet<&String> = before
        .iter()
        .filter(|name| !after.contains(*name))
        .collect();
    if dropped.is_empty() {
        return None;
    }
    let mut ranges: Vec<(usize, usize, Vec<String>)> = Vec::new();
    new.doc.descendants(|node, pos, _, _| {
        if node.kind != NodeKind::MdxImport {
            return true;
        }
        let statement = node
            .attrs
            .get("statement")
            .and_then(Value::as_str)
            .unwrap_or("");
        let names = posto_core::mdx::mdx::import_info(statement).names;
        if !names.is_empty()
            && names.iter().all(|name| !after.contains(name))
            && names.iter().any(|name| dropped.contains(name))
        {
            ranges.push((pos, pos + node.node_size(), names));
        }
        false
    });
    if ranges.is_empty() {
        return None;
    }
    // The names can be used without a tag too, as in `{rows.length}`.
    let used = used_names(&serialize(&new.doc, MarkdownOptions::MDX));
    ranges.retain(|(_, _, names)| names.iter().all(|name| !used.contains(name)));
    let mut tr = new.tr();
    for (from, to, _) in ranges.into_iter().rev() {
        tr.delete(from, to).ok()?;
    }
    Some(tr)
}
