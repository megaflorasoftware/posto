//! Markdown and MDX to the document model and back, the way the desktop
//! editor does it today: `@tiptap/markdown` over `marked`, with the
//! extensions `BodyEditor.tsx` registers. A file saved here comes out byte for
//! byte as the TypeScript editor writes it, except where that loses content:
//! tables, comments, links around images and what's nested under numbers are
//! kept here, as are checkboxes, footnotes, entities, escapes and MDX
//! expressions (`tests/markdown_kept.rs`). [`round_trip`] finds what's still lost.
//!
//! Another difference: TipTap registers tokenizers on the global `marked`, so in
//! the app `.md` editors also run the MDX tokenizers once an `.mdx` file has
//! been opened. Here each mode always gets its own tokenizers.

mod braces;
mod entities;
mod extensions;
mod html;
pub(crate) mod js;
mod json;
mod loss;
pub mod marked;
pub mod media;
mod normalize;
mod parse;
mod serialize;
mod table;

use crate::model::Node;
use std::sync::Arc;

pub use entities::Entities;
pub use loss::{round_trip, would_lose_content, RoundTrip};
pub use normalize::{
    clear_component_raw, ensure_trailing_paragraph, sync_slots, ComponentSchemas, SlotSchema,
};
pub use posto_core::BodySyntax;
pub use table::{read_table, ColumnAlign, Table};

/// The document the editor holds right after loading `markdown` (a body
/// without frontmatter; for MDX, without the leading imports, see
/// [`crate::document`]).
///
/// Like TipTap, this can return a document the schema rejects (a heading
/// inside a list item, a paragraph inside a paragraph); [`round_trip`]
/// reports those.
pub fn parse(markdown: &str, syntax: BodySyntax) -> Arc<Node> {
    let mut lexer = marked::Lexer::new(extensions::registered(syntax.is_mdx()));
    let tokens = lexer.lex(markdown);
    let doc = parse::Parser.parse_document(&tokens);
    let doc = if doc.content.as_ref().is_some_and(|c| !c.is_empty()) {
        doc
    } else {
        // TipTap keeps the markdown string as the content when it parses to
        // nothing, and the editor then reads that string as HTML.
        html::html_document(markdown)
    };
    // `nodeFromJSON` only fails on unknown types or empty text nodes, which
    // the parser never builds; TipTap would show an empty paragraph then.
    json::to_model(&doc).unwrap_or_else(|_| json::empty_document())
}

/// The markdown `editor.getMarkdown()` returns for `doc`.
pub fn serialize(doc: &Node, syntax: BodySyntax) -> String {
    serialize_with(doc, syntax, &Entities::default())
}

/// [`serialize`], with the entities the file was using.
pub fn serialize_with(doc: &Node, syntax: BodySyntax, entities: &Entities) -> String {
    serialize::serialize_doc(doc, syntax, entities)
}

/// What the app saves after loading `markdown` and making its first
/// transaction (which adds the trailing paragraph): parse, then serialize.
pub fn normalize(markdown: &str, syntax: BodySyntax) -> String {
    let doc = ensure_trailing_paragraph(&parse(markdown, syntax));
    serialize_with(&doc, syntax, &Entities::of(markdown))
}
