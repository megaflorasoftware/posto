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
    /// Syntax kept as its source: a template tag, or an export or expression
    /// in MDX. The name is the one the TypeScript editor has for it.
    #[serde(rename = "mdxRawBlock")]
    RawBlock,
    /// The same among text, or an inline component.
    #[serde(rename = "mdxRawInline")]
    RawInline,
    HtmlBlock,
    HtmlInline,
    /// Markdown kept as its source: a table, or a footnote that is more than
    /// a paragraph.
    MarkdownBlock,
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
    /// The content size, remembered once asked. Without it every position
    /// lookup walks the whole document, which in a long one costs more
    /// than a keystroke may.
    #[serde(skip)]
    pub(crate) size_cache: SizeCache,
}

/// A remembered content size. It belongs to the content it was computed
/// from (its length and buffer), so pushing to, removing from or replacing
/// `content` after the fact is noticed; overwriting a child in place is not,
/// so build a new node for that instead. Clones start empty, and it never
/// makes two nodes unequal.
#[derive(Default)]
pub(crate) struct SizeCache(std::sync::OnceLock<(usize, usize, usize)>);

impl SizeCache {
    fn get(&self, content: &[Arc<Node>]) -> usize {
        let key = (content.len(), content.as_ptr() as usize);
        if let Some(&(len, ptr, size)) = self.0.get() {
            if (len, ptr) == key {
                return size;
            }
            return sum_sizes(content);
        }
        let size = sum_sizes(content);
        let _ = self.0.set((key.0, key.1, size));
        size
    }
}

fn sum_sizes(content: &[Arc<Node>]) -> usize {
    content.iter().map(|child| child.node_size()).sum()
}

impl Clone for SizeCache {
    fn clone(&self) -> Self {
        SizeCache::default()
    }
}

impl PartialEq for SizeCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for SizeCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

impl NodeKind {
    pub fn is_text(self) -> bool {
        self == Self::Text
    }

    pub fn is_inline(self) -> bool {
        matches!(
            self,
            Self::Text | Self::HardBreak | Self::Image | Self::RawInline | Self::HtmlInline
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
                | Self::RawBlock
                | Self::RawInline
                | Self::HtmlBlock
                | Self::HtmlInline
                | Self::MarkdownBlock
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
            size_cache: SizeCache::default(),
        }
    }

    pub fn text(text: impl Into<Arc<str>>, marks: Vec<Mark>) -> Self {
        Self {
            kind: NodeKind::Text,
            attrs: Attrs::new(),
            content: Vec::new(),
            marks,
            text: Some(text.into()),
            size_cache: SizeCache::default(),
        }
    }

    /// Length of the content, excluding this node's own opening and closing.
    pub fn content_size(&self) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        self.size_cache.get(&self.content)
    }

    pub fn node_size(&self) -> usize {
        match &self.text {
            Some(text) => text.len(),
            None if self.kind.is_leaf() => 1,
            None => self.content_size() + 2,
        }
    }
}
