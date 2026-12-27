//! The body editor's schema: which nodes may contain which, which marks they
//! allow, and the flags ProseMirror's algorithms consult. It mirrors the
//! schema TipTap builds from the extensions in `BodyEditor.tsx` (StarterKit
//! without link and underline, Mantine's Link, the two image nodes, the HTML
//! nodes and, in MDX files, the MDX nodes). The MDX nodes are always part of
//! this schema; Markdown files simply never contain them.
//!
//! Content expressions are all of the form "a sequence of terms, each a set of
//! node kinds with a minimum of zero or one and an optional repeat", so the
//! content matcher in `content.rs` walks terms instead of compiling a DFA.

use super::{Attrs, Mark, MarkKind, Node, NodeKind};
use serde_json::{json, Value};
use std::sync::Arc;

/// Node kinds in TipTap's schema order. Order matters: it decides which type
/// fills a gap (`paragraph` for blocks) and which wrapper `find_wrapping`
/// tries first.
pub const SCHEMA_ORDER: [NodeKind; 21] = [
    NodeKind::Paragraph,
    NodeKind::Blockquote,
    NodeKind::BulletList,
    NodeKind::CodeBlock,
    NodeKind::Doc,
    NodeKind::HardBreak,
    NodeKind::Heading,
    NodeKind::HorizontalRule,
    NodeKind::ListItem,
    NodeKind::OrderedList,
    NodeKind::Text,
    NodeKind::BlockImage,
    NodeKind::Image,
    NodeKind::HtmlBlock,
    NodeKind::HtmlInline,
    NodeKind::MdxImport,
    NodeKind::MdxComponent,
    NodeKind::MdxSlot,
    NodeKind::RawBlock,
    NodeKind::RawInline,
    NodeKind::MarkdownBlock,
];

/// Mark kinds by rank, which is also the order marks are kept in on a node.
pub const MARK_ORDER: [MarkKind; 5] = [
    MarkKind::Link,
    MarkKind::Bold,
    MarkKind::Code,
    MarkKind::Italic,
    MarkKind::Strike,
];

/// A set of node kinds as a bit mask over `NodeKind` discriminants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KindSet(u32);

impl KindSet {
    pub const EMPTY: KindSet = KindSet(0);

    pub const fn of(kind: NodeKind) -> KindSet {
        KindSet(1 << kind as u32)
    }

    pub const fn with(self, kind: NodeKind) -> KindSet {
        KindSet(self.0 | 1 << kind as u32)
    }

    pub const fn contains(self, kind: NodeKind) -> bool {
        self.0 & (1 << kind as u32) != 0
    }

    pub const fn intersects(self, other: KindSet) -> bool {
        self.0 & other.0 != 0
    }

    /// Members in schema order.
    pub fn iter(self) -> impl Iterator<Item = NodeKind> {
        SCHEMA_ORDER
            .into_iter()
            .filter(move |kind| self.contains(*kind))
    }
}

pub const BLOCK_GROUP: KindSet = KindSet::EMPTY
    .with(NodeKind::Paragraph)
    .with(NodeKind::Blockquote)
    .with(NodeKind::BulletList)
    .with(NodeKind::CodeBlock)
    .with(NodeKind::Heading)
    .with(NodeKind::HorizontalRule)
    .with(NodeKind::OrderedList)
    .with(NodeKind::BlockImage)
    .with(NodeKind::HtmlBlock)
    .with(NodeKind::MdxImport)
    .with(NodeKind::MdxComponent)
    .with(NodeKind::RawBlock)
    .with(NodeKind::MarkdownBlock);

pub const INLINE_GROUP: KindSet = KindSet::EMPTY
    .with(NodeKind::HardBreak)
    .with(NodeKind::Text)
    .with(NodeKind::Image)
    .with(NodeKind::HtmlInline)
    .with(NodeKind::RawInline);

pub const LIST_GROUP: KindSet = KindSet::EMPTY
    .with(NodeKind::BulletList)
    .with(NodeKind::OrderedList);

/// One term of a content expression: `types{min,}` when `repeat`, else
/// `types{min,1}`.
#[derive(Clone, Copy, Debug)]
pub struct Term {
    pub types: KindSet,
    pub min: u8,
    pub repeat: bool,
}

const fn term(types: KindSet, min: u8, repeat: bool) -> Term {
    Term { types, min, repeat }
}

const BLOCK_PLUS: &[Term] = &[term(BLOCK_GROUP, 1, true)];
const INLINE_STAR: &[Term] = &[term(INLINE_GROUP, 0, true)];
const TEXT_STAR: &[Term] = &[term(KindSet::of(NodeKind::Text), 0, true)];
const LIST_ITEM_PLUS: &[Term] = &[term(KindSet::of(NodeKind::ListItem), 1, true)];
const LIST_ITEM: &[Term] = &[
    term(KindSet::of(NodeKind::Paragraph), 1, false),
    term(BLOCK_GROUP, 0, true),
];
const SLOT_STAR: &[Term] = &[term(KindSet::of(NodeKind::MdxSlot), 0, true)];
const EMPTY: &[Term] = &[];

impl NodeKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Paragraph => "paragraph",
            Self::Heading => "heading",
            Self::Blockquote => "blockquote",
            Self::BulletList => "bulletList",
            Self::OrderedList => "orderedList",
            Self::ListItem => "listItem",
            Self::CodeBlock => "codeBlock",
            Self::HorizontalRule => "horizontalRule",
            Self::HardBreak => "hardBreak",
            Self::Text => "text",
            Self::Image => "image",
            Self::BlockImage => "blockImage",
            Self::MdxImport => "mdxImport",
            Self::MdxComponent => "mdxComponent",
            Self::MdxSlot => "mdxSlot",
            Self::RawBlock => "mdxRawBlock",
            Self::RawInline => "mdxRawInline",
            Self::HtmlBlock => "htmlBlock",
            Self::HtmlInline => "htmlInline",
            Self::MarkdownBlock => "markdownBlock",
        }
    }

    pub fn from_name(name: &str) -> Option<NodeKind> {
        SCHEMA_ORDER.into_iter().find(|kind| kind.name() == name)
    }

    pub(crate) fn terms(self) -> &'static [Term] {
        match self {
            Self::Doc | Self::Blockquote | Self::MdxSlot => BLOCK_PLUS,
            Self::Paragraph | Self::Heading => INLINE_STAR,
            Self::CodeBlock => TEXT_STAR,
            Self::BulletList | Self::OrderedList => LIST_ITEM_PLUS,
            Self::ListItem => LIST_ITEM,
            Self::MdxComponent => SLOT_STAR,
            _ => EMPTY,
        }
    }

    pub fn is_block(self) -> bool {
        !self.is_inline()
    }

    pub fn in_group_block(self) -> bool {
        BLOCK_GROUP.contains(self)
    }

    pub fn is_list(self) -> bool {
        LIST_GROUP.contains(self)
    }

    /// Holds inline content (a textblock), as ProseMirror's `inlineContent`.
    pub fn inline_content(self) -> bool {
        self.is_textblock()
    }

    /// Leaves and nodes declared `atom`: the cursor never goes inside.
    pub fn is_atom(self) -> bool {
        self.is_leaf()
    }

    pub fn is_isolating(self) -> bool {
        matches!(self, Self::MdxComponent | Self::MdxSlot)
    }

    pub fn is_defining(self) -> bool {
        matches!(
            self,
            Self::Blockquote
                | Self::CodeBlock
                | Self::Heading
                | Self::ListItem
                | Self::MdxComponent
                | Self::MdxSlot
        )
    }

    /// Whether a node selection may select a node of this kind.
    pub fn is_selectable(self) -> bool {
        !matches!(self, Self::Text | Self::HardBreak | Self::MdxSlot)
    }

    pub fn is_draggable(self) -> bool {
        matches!(self, Self::Image | Self::BlockImage)
    }

    pub fn is_code(self) -> bool {
        self == Self::CodeBlock
    }

    /// Whether children of this node may carry `mark`.
    pub fn allows_mark(self, mark: MarkKind) -> bool {
        match self {
            Self::Paragraph | Self::Heading => true,
            _ => {
                let _ = mark;
                false
            }
        }
    }

    pub fn allows_marks(self, marks: &[Mark]) -> bool {
        marks.iter().all(|mark| self.allows_mark(mark.kind))
    }

    /// Text a leaf contributes to `text_between` when no leaf text is given.
    pub fn leaf_text(self) -> &'static str {
        match self {
            Self::HardBreak => "\n",
            _ => "",
        }
    }

    /// Attribute names and defaults, in declaration order.
    pub fn attr_defaults(self) -> Vec<(&'static str, Value)> {
        match self {
            Self::Heading => vec![("level", json!(1))],
            Self::CodeBlock => vec![("language", Value::Null)],
            Self::OrderedList => vec![("start", json!(1)), ("type", Value::Null)],
            Self::Image | Self::BlockImage => vec![
                ("src", Value::Null),
                ("alt", Value::Null),
                ("title", Value::Null),
                ("width", Value::Null),
                ("height", Value::Null),
            ],
            Self::MdxImport => vec![("statement", json!(""))],
            Self::MdxComponent => vec![
                ("name", json!("")),
                ("props", json!([])),
                ("propsSource", json!("")),
                ("raw", Value::Null),
            ],
            Self::MdxSlot => vec![("slot", Value::Null)],
            Self::RawBlock
            | Self::RawInline
            | Self::HtmlBlock
            | Self::HtmlInline
            | Self::MarkdownBlock => vec![("source", json!(""))],
            _ => Vec::new(),
        }
    }

    /// Fills in defaults and drops unknown attributes, as ProseMirror's
    /// `computeAttrs` does.
    pub fn compute_attrs(self, given: &Attrs) -> Attrs {
        let mut attrs = Attrs::new();
        for (name, default) in self.attr_defaults() {
            let value = given.get(name).cloned().unwrap_or(default);
            attrs.insert(name.to_string(), value);
        }
        for name in self.optional_attrs() {
            if let Some(value) = given.get(*name).filter(|value| !value.is_null()) {
                attrs.insert(name.to_string(), value.clone());
            }
        }
        attrs
    }

    /// Attributes that TipTap doesn't have, which only some nodes have here: a
    /// task's checkbox, how a component is written if that's not as JSX, and
    /// what's between its tags if that isn't Markdown.
    pub(crate) fn optional_attrs(self) -> &'static [&'static str] {
        match self {
            Self::ListItem => &["checked"],
            Self::MdxComponent => &["form", "content"],
            _ => &[],
        }
    }
}

impl MarkKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Bold => "bold",
            Self::Code => "code",
            Self::Italic => "italic",
            Self::Strike => "strike",
        }
    }

    pub fn from_name(name: &str) -> Option<MarkKind> {
        MARK_ORDER.into_iter().find(|kind| kind.name() == name)
    }

    pub fn rank(self) -> usize {
        self as usize
    }

    /// Whether typing at the mark's edge continues it. Link is inclusive
    /// because TipTap ties it to the `autolink` option, which is on.
    pub fn inclusive(self) -> bool {
        true
    }

    /// The code mark excludes every other mark; the rest exclude only
    /// themselves.
    pub fn excludes(self, other: MarkKind) -> bool {
        self == other || self == Self::Code
    }

    pub fn is_code(self) -> bool {
        self == Self::Code
    }

    pub fn attr_defaults(self) -> Vec<(&'static str, Value)> {
        match self {
            Self::Link => vec![
                ("href", Value::Null),
                ("target", json!("_blank")),
                ("rel", json!("noopener noreferrer nofollow")),
                ("class", Value::Null),
                ("title", Value::Null),
            ],
            _ => Vec::new(),
        }
    }

    pub fn compute_attrs(self, given: &Attrs) -> Attrs {
        let mut attrs = Attrs::new();
        for (name, default) in self.attr_defaults() {
            let value = given.get(name).cloned().unwrap_or(default);
            attrs.insert(name.to_string(), value);
        }
        attrs
    }
}

/// A schema violation found by [`check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError(pub String);

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SchemaError {}

/// Checks that `node` and its descendants conform to the schema: content
/// expressions, allowed marks, mark sets in order without duplicates or
/// excluded pairs, text only in text nodes and never empty, and no unknown
/// attributes.
pub fn check(node: &Node) -> Result<(), SchemaError> {
    check_with(node, true)
}

/// [`check`] without the rules on which marks go together. Bold code is common
/// in Markdown, and does no harm.
pub fn check_content(node: &Node) -> Result<(), SchemaError> {
    check_with(node, false)
}

fn check_with(node: &Node, marks: bool) -> Result<(), SchemaError> {
    let kind = node.kind;
    if kind.is_text() {
        match &node.text {
            Some(text) if !text.is_empty() => {}
            _ => return Err(SchemaError("empty text node".into())),
        }
        if !node.content.is_empty() {
            return Err(SchemaError("text node with content".into()));
        }
    } else if node.text.is_some() {
        return Err(SchemaError(format!("{} node with text", kind.name())));
    }
    if kind.is_leaf() && !node.content.is_empty() {
        return Err(SchemaError(format!("leaf {} with content", kind.name())));
    }
    let defaults = kind.attr_defaults();
    for name in node.attrs.keys() {
        let optional = kind.optional_attrs().contains(&name.as_str());
        if !optional && !defaults.iter().any(|(known, _)| known == name) {
            return Err(SchemaError(format!(
                "unknown attribute {name} on {}",
                kind.name()
            )));
        }
    }
    if marks {
        check_mark_set(&node.marks)?;
    }
    if !super::content::valid_content(kind, &node.content) {
        let names: Vec<_> = node.content.iter().map(|child| child.kind.name()).collect();
        return Err(SchemaError(format!(
            "invalid content for {}: {}",
            kind.name(),
            names.join(", ")
        )));
    }
    for (index, child) in node.content.iter().enumerate() {
        if !kind.allows_marks(&child.marks) {
            return Err(SchemaError(format!("marks not allowed in {}", kind.name())));
        }
        // Adjacent text with the same marks would have been merged by every
        // operation; a document holding it was built by hand.
        if index > 0 && child.is_text() {
            let before = &node.content[index - 1];
            if before.is_text() && Mark::same_set(&before.marks, &child.marks) {
                return Err(SchemaError(
                    "adjacent text nodes with the same marks".into(),
                ));
            }
        }
        check_with(child, marks)?;
    }
    Ok(())
}

fn check_mark_set(marks: &[Mark]) -> Result<(), SchemaError> {
    let mut set: Vec<Mark> = Vec::new();
    for mark in marks {
        for name in mark.attrs.keys() {
            if !mark
                .kind
                .attr_defaults()
                .iter()
                .any(|(known, _)| known == name)
            {
                return Err(SchemaError(format!(
                    "unknown attribute {name} on {}",
                    mark.kind.name()
                )));
            }
        }
        set = mark.add_to_set(&set);
    }
    if !Mark::same_set(&set, marks) {
        return Err(SchemaError("invalid mark set".into()));
    }
    Ok(())
}

/// ProseMirror's `Node.fromJSON`: reads a node, filling in default
/// attributes on it and its marks and joining adjacent text with the same
/// marks. Unknown types and empty text are errors; content is not checked
/// against the schema (use [`check`]).
pub fn node_from_json(value: &Value) -> Result<Arc<Node>, SchemaError> {
    let object = value
        .as_object()
        .ok_or_else(|| SchemaError("invalid input for Node.fromJSON".into()))?;
    let type_name = object.get("type").and_then(Value::as_str).unwrap_or("");
    let kind = NodeKind::from_name(type_name)
        .ok_or_else(|| SchemaError(format!("unknown node type: {type_name}")))?;
    let mut marks = Vec::new();
    if let Some(list) = object.get("marks") {
        let list = list
            .as_array()
            .ok_or_else(|| SchemaError("invalid mark data for Node.fromJSON".into()))?;
        for mark in list {
            marks.push(mark_from_json(mark)?);
        }
    }
    if kind.is_text() {
        let text = object
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| SchemaError("invalid text node in JSON".into()))?;
        if text.is_empty() {
            return Err(SchemaError("empty text nodes are not allowed".into()));
        }
        return Ok(Arc::new(Node::text(text, marks)));
    }
    let given = match object.get("attrs") {
        Some(Value::Object(map)) => map.clone(),
        _ => Attrs::new(),
    };
    let mut content: Vec<Arc<Node>> = Vec::new();
    if let Some(list) = object.get("content") {
        let list = list
            .as_array()
            .ok_or_else(|| SchemaError("invalid input for Fragment.fromJSON".into()))?;
        for child in list {
            super::fragment::push_node(&mut content, node_from_json(child)?);
        }
    }
    let mut node = Node::new(kind, kind.compute_attrs(&given), content);
    node.marks = marks;
    Ok(Arc::new(node))
}

pub fn mark_from_json(value: &Value) -> Result<Mark, SchemaError> {
    let type_name = value.get("type").and_then(Value::as_str).unwrap_or("");
    let kind = MarkKind::from_name(type_name)
        .ok_or_else(|| SchemaError(format!("there is no mark type {type_name} in this schema")))?;
    let given = match value.get("attrs") {
        Some(Value::Object(map)) => map.clone(),
        _ => Attrs::new(),
    };
    Ok(Mark {
        kind,
        attrs: kind.compute_attrs(&given),
    })
}
