//! TipTap's `JSONContent` while parsing, and its conversion to the document
//! model the way ProseMirror's `Schema.nodeFromJSON` does it: unknown
//! attributes dropped, defaults filled in, marks sorted by rank.

use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use serde_json::{Map, Value};
use std::sync::Arc;

/// A node as TipTap's parse helpers build it. Types are strings because the
/// fallbacks can name node types the schema doesn't have.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct JNode {
    pub kind: String,
    pub attrs: Option<Map<String, Value>>,
    pub content: Option<Vec<JNode>>,
    pub marks: Vec<JMark>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JMark {
    pub kind: String,
    pub attrs: Option<Map<String, Value>>,
}

impl JNode {
    pub fn new(kind: &str) -> Self {
        Self {
            kind: kind.to_string(),
            ..Self::default()
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            text: Some(text.into()),
            ..Self::default()
        }
    }

    /// `helpers.createNode(type, attrs, content)`: empty attrs are dropped.
    pub fn create(
        kind: &str,
        attrs: Option<Map<String, Value>>,
        content: Option<Vec<JNode>>,
    ) -> Self {
        Self {
            kind: kind.to_string(),
            attrs: attrs.filter(|attrs| !attrs.is_empty()),
            content,
            ..Self::default()
        }
    }

    pub fn is_text(&self) -> bool {
        self.kind == "text"
    }
}

/// Why `nodeFromJSON` would throw. TipTap then replaces the whole document
/// with one empty paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidContent(pub String);

fn node_kind(name: &str) -> Option<NodeKind> {
    serde_json::from_value(Value::String(name.to_string())).ok()
}

fn mark_kind(name: &str) -> Option<MarkKind> {
    serde_json::from_value(Value::String(name.to_string())).ok()
}

fn attrs(pairs: &[(&str, Value)]) -> Attrs {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// Attribute defaults per node type, in the schema's declaration order.
pub(crate) fn node_defaults(kind: NodeKind) -> Attrs {
    match kind {
        NodeKind::Heading => attrs(&[("level", Value::from(1))]),
        NodeKind::CodeBlock => attrs(&[("language", Value::Null)]),
        NodeKind::OrderedList => attrs(&[("start", Value::from(1)), ("type", Value::Null)]),
        NodeKind::Image | NodeKind::BlockImage => attrs(&[
            ("src", Value::Null),
            ("alt", Value::Null),
            ("title", Value::Null),
            ("width", Value::Null),
            ("height", Value::Null),
        ]),
        NodeKind::HtmlBlock
        | NodeKind::HtmlInline
        | NodeKind::MdxRawBlock
        | NodeKind::MdxRawInline
        | NodeKind::MarkdownBlock => attrs(&[("source", Value::from(""))]),
        NodeKind::MdxImport => attrs(&[("statement", Value::from(""))]),
        NodeKind::MdxComponent => attrs(&[
            ("name", Value::from("")),
            ("props", Value::Array(Vec::new())),
            ("propsSource", Value::from("")),
            ("raw", Value::Null),
        ]),
        NodeKind::MdxSlot => attrs(&[("slot", Value::Null)]),
        _ => Attrs::new(),
    }
}

pub(crate) fn mark_defaults(kind: MarkKind) -> Attrs {
    match kind {
        MarkKind::Link => attrs(&[
            ("href", Value::Null),
            ("target", Value::from("_blank")),
            ("rel", Value::from("noopener noreferrer nofollow")),
            ("class", Value::Null),
            ("title", Value::Null),
        ]),
        _ => Attrs::new(),
    }
}

/// ProseMirror's `computeAttrs`: every declared attribute, given or default.
fn compute_attrs(defaults: Attrs, given: Option<&Map<String, Value>>) -> Attrs {
    defaults
        .into_iter()
        .map(|(key, default)| {
            let value = given.and_then(|g| g.get(&key)).cloned().unwrap_or(default);
            (key, value)
        })
        .collect()
}

pub(crate) fn to_model(node: &JNode) -> Result<Arc<Node>, InvalidContent> {
    let kind = node_kind(&node.kind)
        .ok_or_else(|| InvalidContent(format!("Unknown node type: {}", node.kind)))?;
    let mut marks = Vec::with_capacity(node.marks.len());
    for mark in &node.marks {
        let kind = mark_kind(&mark.kind)
            .ok_or_else(|| InvalidContent(format!("There is no mark type {}", mark.kind)))?;
        marks.push(Mark {
            kind,
            attrs: compute_attrs(mark_defaults(kind), mark.attrs.as_ref()),
        });
    }
    // `Mark.setFrom` sorts by rank, stably.
    marks.sort_by_key(|mark| mark.kind);
    if kind == NodeKind::Text {
        let text = node.text.as_deref().unwrap_or("");
        if text.is_empty() {
            return Err(InvalidContent("Empty text nodes are not allowed".into()));
        }
        return Ok(Arc::new(Node::text(text, marks)));
    }
    let content = node
        .content
        .iter()
        .flatten()
        .map(to_model)
        .collect::<Result<Vec<_>, _>>()?;
    let mut attrs = compute_attrs(node_defaults(kind), node.attrs.as_ref());
    let checked = node.attrs.as_ref().and_then(|given| given.get("checked"));
    if let (NodeKind::ListItem, Some(checked)) = (kind, checked) {
        attrs.insert("checked".into(), checked.clone());
    }
    let mut node = Node::new(kind, attrs, content);
    node.marks = marks;
    Ok(Arc::new(node))
}

/// What TipTap shows when content fails to load: one empty paragraph.
pub(crate) fn empty_document() -> Arc<Node> {
    let paragraph = Arc::new(Node::new(NodeKind::Paragraph, Attrs::new(), Vec::new()));
    Arc::new(Node::new(NodeKind::Doc, Attrs::new(), vec![paragraph]))
}
