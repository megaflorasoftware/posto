//! HTML entities such as `&copy;`. The document holds the characters they
//! stand for, and saving writes them the way the file did. TypeScript reads
//! only `&amp;`, `&lt;`, `&gt;` and `&quot;`, and escapes the rest.

use super::js::js_re;
use crate::model::{MarkKind, Node, NodeKind};
use posto_core::seo::head::decode_html;
use std::sync::Arc;

/// How a file writes characters it has entities for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entities(Vec<(char, String)>);

enum Meaning {
    Char(char),
    /// Braces are code in MDX, and white space is trimmed or runs together,
    /// so the document keeps the source of these. So it does for the few
    /// entities that stand for several characters.
    Source,
    /// Not an entity.
    Text,
}

fn entity_regex() -> &'static regex::Regex {
    js_re!(r"&(?:#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|[A-Za-z][A-Za-z0-9]{1,31});")
}

fn meaning(entity: &str) -> Meaning {
    let decoded = decode_html(entity);
    let mut chars = decoded.chars();
    match (chars.next(), chars.next()) {
        // HTML reads some names without their `;`, as in `&notit;`. Markdown
        // doesn't.
        _ if decoded == entity || (decoded.len() > 1 && decoded.ends_with(';')) => Meaning::Text,
        (Some(ch), None) if !ch.is_ascii_whitespace() && !matches!(ch, '{' | '}') => {
            Meaning::Char(ch)
        }
        _ => Meaning::Source,
    }
}

/// Markdown text with its entities read.
pub(crate) fn decode_text(text: &str) -> String {
    entity_regex()
        .replace_all(text, |caps: &regex::Captures| {
            let entity = &caps[0];
            match meaning(entity) {
                Meaning::Char(ch) => ch.to_string(),
                _ => entity.to_string(),
            }
        })
        .into_owned()
}

/// Whether `text` starts with an entity.
pub(crate) fn is_entity(text: &str) -> bool {
    let found = entity_regex().find(text).filter(|m| m.start() == 0);
    found.is_some_and(|found| !matches!(meaning(found.as_str()), Meaning::Text))
}

/// The length of the entity `text` starts with, if the document keeps its
/// source.
pub(crate) fn source_length(text: &str) -> Option<usize> {
    let found = entity_regex().find(text).filter(|m| m.start() == 0)?;
    matches!(meaning(found.as_str()), Meaning::Source).then(|| found.end())
}

/// Stands in for the entity at an index while a document is written. The
/// character itself won't do, as it can also be in code, and no-break spaces
/// would be taken for white space.
fn placeholder(index: usize) -> Option<char> {
    char::from_u32(0xF0000 + u32::try_from(index).ok()?)
}

impl Entities {
    /// The entities `markdown` has. Characters it also has as themselves are
    /// left out, and so are ASCII ones, which would be in the way of typing.
    pub fn of(markdown: &str) -> Self {
        let mut found: Vec<(char, String)> = Vec::new();
        for entity in entity_regex().find_iter(markdown) {
            if let Meaning::Char(ch) = meaning(entity.as_str()) {
                let known = found.iter().any(|(known, _)| *known == ch);
                if !known && !ch.is_ascii() && !markdown.contains(ch) {
                    found.push((ch, entity.as_str().to_string()));
                }
            }
        }
        Self(found)
    }

    /// `doc` with placeholders for these characters outside of code.
    pub(super) fn mask(&self, doc: &Node) -> Option<Node> {
        if self.0.is_empty() {
            return None;
        }
        map_text(doc, &mut |text| {
            if !self.0.iter().any(|(ch, _)| text.contains(*ch)) {
                return None;
            }
            let stand_in = |ch| {
                let index = self.0.iter().position(|(known, _)| *known == ch);
                index.and_then(placeholder).unwrap_or(ch)
            };
            Some(text.chars().map(stand_in).collect())
        })
    }

    pub(super) fn unmask(&self, markdown: String) -> String {
        let mut markdown = markdown;
        for (index, (_, entity)) in self.0.iter().enumerate() {
            if let Some(stand_in) = placeholder(index) {
                markdown = markdown.replace(stand_in, entity);
            }
        }
        markdown
    }
}

/// `node` with its text outside of code replaced by what `map` returns, or
/// `None` if that changes nothing.
fn map_text(node: &Node, map: &mut impl FnMut(&str) -> Option<String>) -> Option<Node> {
    if node.kind == NodeKind::CodeBlock {
        return None;
    }
    if let Some(text) = &node.text {
        let code = node.marks.iter().any(|mark| mark.kind == MarkKind::Code);
        let mapped = if code { None } else { map(text) };
        return mapped.map(|text| Node::text(text, node.marks.clone()));
    }
    let mut mapped: Option<Node> = None;
    for (index, child) in node.content.iter().enumerate() {
        if let Some(child) = map_text(child, map) {
            mapped.get_or_insert_with(|| node.clone()).content[index] = Arc::new(child);
        }
    }
    mapped
}
