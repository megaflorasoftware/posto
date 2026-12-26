//! TipTap's `insertContent` / `insertContentAt` and the content conversion
//! behind them (`createNodeFromContent`).

use super::{resolve, Cx};
use crate::model::{check, node_from_json, Node};
use crate::state::selection_to_insertion_end;
use posto_core::BodySyntax;
use serde_json::Value;
use std::sync::Arc;

/// What to insert: TipTap JSON (a node or a list of nodes), an HTML string
/// parsed with the schema's rules, or nodes.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Json(Value),
    Html(String),
    Nodes(Vec<Arc<Node>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InsertOptions {
    /// Put the caret after the inserted content.
    pub update_selection: bool,
}

impl Default for InsertOptions {
    fn default() -> Self {
        InsertOptions {
            update_selection: true,
        }
    }
}

/// TipTap's `createNodeFromContent` without content checking: invalid JSON
/// becomes empty content, as TipTap does after warning.
fn create_nodes(content: &Content, syntax: &BodySyntax) -> Vec<Arc<Node>> {
    match content {
        Content::Nodes(nodes) => nodes.clone(),
        Content::Html(html) => crate::clipboard::parse_html_content_with(html, syntax),
        Content::Json(Value::Array(items)) if !items.is_empty() => {
            let mut nodes = Vec::new();
            for item in items {
                match node_from_json(item) {
                    Ok(node) => nodes.push(node),
                    Err(_) => return Vec::new(),
                }
            }
            // Fragment.fromArray joins adjacent text with equal marks.
            crate::model::fragment::from_array(nodes)
        }
        Content::Json(value) => match node_from_json(value) {
            Ok(node) => vec![node],
            Err(_) => Vec::new(),
        },
    }
}

/// The text TipTap inserts when the content is only unmarked text: taken
/// from the original value, not the parsed nodes.
fn plain_text(content: &Content, nodes: &[Arc<Node>]) -> String {
    match content {
        Content::Html(html) => html.clone(),
        Content::Json(Value::Array(items)) => items
            .iter()
            .map(|item| item.get("text").and_then(Value::as_str).unwrap_or(""))
            .collect(),
        Content::Json(value) => value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        Content::Nodes(_) => nodes.iter().map(|n| n.text_str()).collect(),
    }
}

pub(crate) fn insert_content_at(
    cx: &mut Cx,
    from: usize,
    to: usize,
    content: &Content,
    options: &crate::commands::InsertOptions,
) -> bool {
    if !cx.dispatch {
        return true;
    }
    let nodes = create_nodes(content, &cx.state.config.syntax);
    let (mut from, mut to) = (from, to);
    let mut only_text = true;
    let mut only_block = true;
    for node in &nodes {
        // TipTap checks every node and throws on invalid content.
        if check(node).is_err() {
            return cx.fail();
        }
        only_text = only_text && node.is_text() && node.marks.is_empty();
        only_block = only_block && node.is_block();
    }
    let doc = cx.doc();
    if from == to && only_block {
        if let Some(resolved) = resolve(&doc, from) {
            let parent = resolved.parent();
            if parent.is_textblock() && !parent.kind.is_code() && parent.child_count() == 0 {
                from -= 1;
                to += 1;
            }
        }
    }
    if only_text {
        let text = plain_text(content, &nodes);
        if cx.tr.insert_text(&text, Some((from, to))).is_err() {
            return cx.fail();
        }
    } else {
        let Some(start) = resolve(&doc, from) else {
            return false;
        };
        let parent = start.parent();
        let text_selection = parent.is_text() || parent.is_textblock();
        if start.parent_offset == 0 && text_selection && parent.content_size() > 0 && only_block {
            from = from.saturating_sub(1);
        }
        if cx.tr.replace_with(from, to, nodes).is_err() {
            return cx.fail();
        }
    }
    if options.update_selection && !cx.tr.steps.is_empty() {
        let last = cx.tr.steps.len() - 1;
        let _ = selection_to_insertion_end(cx.tr, last, -1);
    }
    true
}
