//! The document tree. It follows ProseMirror's model, and serializes to the
//! same JSON TipTap produces, so documents compare directly with golden
//! fixtures generated from the TypeScript editor.
//!
//! Positions differ from ProseMirror in one way: text counts UTF-8 bytes, not
//! UTF-16 units, because that is how GPUI indexes shaped lines.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

pub type Attrs = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    Doc,
    Paragraph,
    Heading,
    Blockquote,
    BulletList,
    OrderedList,
    ListItem,
    CodeBlock,
    HorizontalRule,
    HardBreak,
    Text,
    Image,
    BlockImage,
    MdxImport,
    MdxComponent,
    MdxSlot,
    MdxRawBlock,
    MdxRawInline,
    HtmlBlock,
    HtmlInline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkKind {
    Link,
    Bold,
    Code,
    Italic,
    Strike,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    #[serde(rename = "type")]
    pub kind: MarkKind,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attrs: Attrs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    #[serde(rename = "type")]
    pub kind: NodeKind,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub attrs: Attrs,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<Arc<Node>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// Set only on text nodes, and never empty there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Arc<str>>,
}

impl NodeKind {
    pub fn is_text(self) -> bool {
        self == Self::Text
    }

    pub fn is_inline(self) -> bool {
        matches!(
            self,
            Self::Text | Self::HardBreak | Self::Image | Self::MdxRawInline | Self::HtmlInline
        )
    }

    /// Holds inline content directly.
    pub fn is_textblock(self) -> bool {
        matches!(self, Self::Paragraph | Self::Heading | Self::CodeBlock)
    }

    /// Has no editable content: one position wide.
    pub fn is_leaf(self) -> bool {
        matches!(
            self,
            Self::HorizontalRule
                | Self::HardBreak
                | Self::Image
                | Self::BlockImage
                | Self::MdxImport
                | Self::MdxRawBlock
                | Self::MdxRawInline
                | Self::HtmlBlock
                | Self::HtmlInline
        )
    }
}

impl Node {
    pub fn new(kind: NodeKind, attrs: Attrs, content: Vec<Arc<Node>>) -> Self {
        Self {
            kind,
            attrs,
            content,
            marks: Vec::new(),
            text: None,
        }
    }

    pub fn text(text: impl Into<Arc<str>>, marks: Vec<Mark>) -> Self {
        Self {
            kind: NodeKind::Text,
            attrs: Attrs::new(),
            content: Vec::new(),
            marks,
            text: Some(text.into()),
        }
    }

    /// Length of the content, excluding this node's own opening and closing.
    pub fn content_size(&self) -> usize {
        self.content.iter().map(|child| child.node_size()).sum()
    }

    pub fn node_size(&self) -> usize {
        match &self.text {
            Some(text) => text.len(),
            None if self.kind.is_leaf() => 1,
            None => self.content_size() + 2,
        }
    }
}
