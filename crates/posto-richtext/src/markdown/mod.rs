//! Markdown and MDX to the document model and back. The parser follows the
//! TypeScript desktop editor: `@tiptap/markdown` over `marked`, with the
//! extensions `BodyEditor.tsx` registers.
//!
//! Saving goes through [`Original`], which leaves what wasn't edited as the file
//! has it. [`serialize`] writes Markdown for blocks that are new, or whose edits
//! can't be made in their source. What it writes differs from the TypeScript
//! where that loses content or escapes text that doesn't need it
//! (`tests/markdown_golden.rs` lists where), and [`Original::loss`] finds what's
//! still lost.
//!
//! Another difference: TipTap registers tokenizers on the global `marked`, so in
//! the app `.md` editors also run the MDX tokenizers once an `.mdx` file has
//! been opened. Here each mode always gets its own tokenizers.

mod braces;
mod entities;
mod escape;
mod extensions;
mod html;
pub(crate) mod js;
mod json;
mod loss;
pub mod marked;
pub mod media;
mod merge;
mod normalize;
mod original;
mod parse;
pub(crate) mod serialize;
mod sources;
mod stand_ins;
mod table;
pub(crate) mod templates;

use crate::model::Node;
use entities::Entities;
use std::collections::BTreeSet;
use std::sync::Arc;

pub use loss::{round_trip, Loss, RoundTrip};
pub use normalize::{
    clear_component_raw, ensure_trailing_paragraph, sync_slots, ComponentSchemas, SlotSchema,
};
pub use original::Original;
pub use posto_core::BodySyntax;
pub use table::{read_table, ColumnAlign, Table};

/// How a file writes what Markdown has several ways for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Style {
    entities: Entities,
    /// The names of its link definitions, `[name]: /address`.
    labels: BTreeSet<String>,
    /// It has addresses that are links without any brackets.
    bare_addresses: bool,
}

impl Style {
    fn of(markdown: &str, links: impl Iterator<Item = String>) -> Self {
        let bare = |line: &str| {
            !line.trim_start().starts_with('[')
                && js::js_re!(r"(?:^\(?|\s\(?)(?:https?://|[\w.+-]+@[\w-]+\.\w)").is_match(line)
        };
        Self {
            entities: Entities::of(markdown),
            labels: links.collect(),
            bare_addresses: markdown.lines().any(bare),
        }
    }

    fn has_label(&self, text: &str) -> bool {
        self.labels.contains(&label(text))
    }
}

fn label(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// The document the editor holds right after loading `markdown` (a body
/// without frontmatter; for MDX, without the leading imports, see
/// [`crate::document`]).
///
/// Like TipTap, this can return a document the schema rejects (a heading
/// inside a list item, a paragraph inside a paragraph); [`round_trip`]
/// reports those.
pub fn parse(markdown: &str, syntax: &BodySyntax) -> Arc<Node> {
    let tokens = extensions::lexer(syntax).lex(markdown);
    let blocks = parse::Parser.parse_document(&tokens);
    document(markdown, blocks)
}

fn document(markdown: &str, blocks: Vec<Vec<json::JNode>>) -> Arc<Node> {
    let content: Vec<_> = blocks.into_iter().flatten().collect();
    let doc = if content.is_empty() {
        // TipTap keeps the markdown string as the content when it parses to
        // nothing, and the editor then reads that string as HTML.
        html::html_document(markdown)
    } else {
        json::JNode::create("doc", None, Some(content))
    };
    // `nodeFromJSON` only fails on unknown types or empty text nodes, which
    // the parser never builds; TipTap would show an empty paragraph then.
    json::to_model(&doc).unwrap_or_else(|_| json::empty_document())
}

/// The markdown `editor.getMarkdown()` returns for `doc`.
pub fn serialize(doc: &Node, syntax: &BodySyntax) -> String {
    serialize_with(doc, syntax, &Style::default())
}

/// [`serialize`], the way the file did it.
pub fn serialize_with(doc: &Node, syntax: &BodySyntax, style: &Style) -> String {
    serialize::serialize_doc(doc, syntax, style)
}

/// What the app saves after loading `markdown` and making its first
/// transaction (which adds the trailing paragraph): parse, then serialize.
pub fn normalize(markdown: &str, syntax: &BodySyntax) -> String {
    let (doc, original) = Original::read(markdown, syntax);
    serialize_with(&ensure_trailing_paragraph(&doc), syntax, original.style())
}
