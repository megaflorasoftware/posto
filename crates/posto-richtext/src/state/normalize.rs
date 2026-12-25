//! Normalizers: what the editor's `appendTransaction` plugins did. Each one
//! looks at the transactions just applied and may append one more, which
//! lands in the same undo step (or none, for slot sync). They run in the
//! order TipTap ran its plugins.

use super::{EditorState, Transaction};
use crate::clipboard::PasteRuleGroup;
use crate::document::used_names;
use crate::markdown::serialize::verbatim;
use crate::markdown::templates::{verbatim_tag, VerbatimTag};
use crate::markdown::{serialize, BodySyntax};
use crate::model::{Attrs, Node, NodeKind};
use crate::transform::Mappable;
use posto_core::ComponentSyntax;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Normalizer {
    /// Typing the tag that ends verbatim content, such as `{% endraw %}`, puts
    /// what's between it and the first one in a node with them.
    JoinVerbatim,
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
    pub fn ordered(syntax: &BodySyntax) -> &'static [Normalizer] {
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
            JoinVerbatim,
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
        const SHORTCODES: &[Normalizer] = &[
            JoinVerbatim,
            PasteRule(P::Link),
            Autolink,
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
        match syntax.components {
            ComponentSyntax::Jsx => MDX,
            ComponentSyntax::Shortcodes(_) => SHORTCODES,
            ComponentSyntax::None => MD,
        }
    }

    pub fn append(
        self,
        trs: &[Transaction],
        old: &EditorState,
        new: &EditorState,
    ) -> Option<Transaction> {
        match self {
            Normalizer::JoinVerbatim => join_verbatim(trs, new),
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

/// Where the transactions that count changed the document, in the one after all
/// of them.
fn changed_positions(trs: &[Transaction], counts: impl Fn(&Transaction) -> bool) -> Vec<usize> {
    let mut positions: Vec<usize> = Vec::new();
    for (t_index, tr) in trs.iter().enumerate() {
        if !tr.doc_changed() || !counts(tr) {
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
    positions
}

fn join_verbatim(trs: &[Transaction], state: &EditorState) -> Option<Transaction> {
    let syntax = &state.config.syntax;
    let source = |node: &Node| {
        let raw = matches!(node.kind, NodeKind::RawBlock | NodeKind::RawInline);
        let source = node.attrs.get("source").filter(|_| raw)?.as_str()?;
        Some(source.to_string())
    };
    let tag = |node: &Node| {
        let source = source(node)?;
        match verbatim_tag(&source, syntax.templates)? {
            VerbatimTag::Opens(name) => Some((true, name.to_string())),
            VerbatimTag::Closes(name) => Some((false, name.to_string())),
        }
    };
    let raw = |kind: NodeKind, source: String| {
        let mut attrs = Attrs::new();
        attrs.insert("source".into(), source.into());
        Arc::new(Node::create(kind, &attrs, Vec::new()))
    };
    for position in changed_positions(trs, |_| true) {
        let position = position.min(state.doc.content_size());
        let Ok(resolved) = state.doc.resolve(position) else {
            continue;
        };
        let block = resolved.parent();
        let closes = |node: &Arc<Node>| tag(node).filter(|(opens, _)| !opens).map(|(_, name)| name);
        let last = block
            .content
            .iter()
            .rposition(|node| closes(node).is_some());
        let Some((last, name)) = last.and_then(|last| Some((last, closes(&block.content[last])?)))
        else {
            continue;
        };
        let opens = |node: &Arc<Node>| tag(node).is_some_and(|(opens, own)| opens && own == name);
        let size = |nodes: &[Arc<Node>]| nodes.iter().map(|node| node.node_size()).sum::<usize>();
        let start = resolved.start(resolved.depth());
        let mut tr = state.tr();
        // In the same text.
        if let Some(first) = block.content[..last].iter().rposition(opens) {
            let parts = &block.content[first..=last];
            let text = Node::create(NodeKind::Paragraph, &Attrs::new(), parts.to_vec());
            let text = verbatim(&text, syntax);
            let from = start + size(&block.content[..first]);
            let node = raw(NodeKind::RawInline, text);
            tr.replace_with(from, from + size(parts), vec![node]).ok()?;
            return Some(tr);
        }
        // On lines of their own.
        if block.content.len() > 1 || resolved.depth() == 0 {
            continue;
        }
        let depth = resolved.depth() - 1;
        let (parent, index) = (resolved.node(depth), resolved.index(depth));
        let first = parent.content[..index]
            .iter()
            .rposition(|node| match &node.content[..] {
                [] => opens(node),
                [only] => opens(only),
                _ => false,
            });
        let Some(first) = first else { continue };
        let blocks = &parent.content[first..=index];
        let lines = blocks
            .iter()
            .filter(|node| node.node_size() > 2 || node.is_atom());
        let lines: Vec<String> = lines.map(|node| verbatim(node, syntax)).collect();
        // Each line of code was typed as a paragraph.
        let between = match ["raw", "verbatim"].contains(&&*name) {
            true => "\n\n",
            false => "\n",
        };
        let from = resolved.start(depth) + size(&parent.content[..first]);
        let node = raw(NodeKind::RawBlock, lines.join(between));
        tr.replace_with(from, from + size(blocks), vec![node])
            .ok()?;
        return Some(tr);
    }
    None
}

fn raw_invalidate(trs: &[Transaction], state: &EditorState) -> Option<Transaction> {
    let positions = changed_positions(trs, |tr| {
        !tr.meta.mdx_slot_sync && !tr.meta.mdx_raw_invalidate
    });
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
            NodeKind::RawBlock | NodeKind::RawInline => {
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
                .any(|child| child.kind == NodeKind::RawInline)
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
    let used = used_names(&serialize(&new.doc, &BodySyntax::MDX));
    ranges.retain(|(_, _, names)| names.iter().all(|name| !used.contains(name)));
    let mut tr = new.tr();
    for (from, to, _) in ranges.into_iter().rev() {
        tr.delete(from, to).ok()?;
    }
    Some(tr)
}
