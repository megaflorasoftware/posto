//! Private characters that stand in for source text while a document is read or
//! written, so that nothing in it is taken for Markdown.

use super::js::js_re;
use super::serialize::code_span;
use super::templates::is_template;
use crate::model::{MarkKind, Node, NodeKind};
use serde_json::Value;
use std::sync::Arc;

/// The sources taken out of a text.
#[derive(Default)]
pub(super) struct Sources(Vec<String>);

/// What's written as its source rather than as text.
pub(super) struct Write<'a> {
    /// How long the part of a text is that starts here, if it does.
    pub length: &'a dyn Fn(&str) -> Option<usize>,
    /// The Markdown for an image or the like that's in a link or in bold text,
    /// for it to be written as part of that.
    pub atom: &'a dyn Fn(&Node) -> String,
    /// The Markdown for a text that is its own link, given what's after it.
    pub address: &'a dyn Fn(&Node, Option<&Node>) -> Option<String>,
}

/// Entities use the private characters before these.
const FIRST: u32 = 0x10_0000;
const COUNT: u32 = 0xFFFE;

fn index(ch: char) -> Option<usize> {
    let index = (ch as u32).checked_sub(FIRST)?;
    (index < COUNT).then_some(index as usize)
}

/// Whether `ch` could be taken for a stand-in. Those in the text itself need
/// one too.
pub(super) fn is_stand_in(ch: char) -> bool {
    index(ch).is_some()
}

impl Sources {
    /// The character for `source`, unless all of them are taken.
    pub fn stand_in(&mut self, source: &str) -> Option<char> {
        let index = u32::try_from(self.0.len())
            .ok()
            .filter(|index| *index < COUNT)?;
        self.0.push(source.to_string());
        char::from_u32(FIRST + index)
    }

    /// A stand-in for each line, as a list or quote has to indent them.
    fn stand_in_lines(&mut self, source: &str, out: &mut String) {
        for (index, line) in source.split('\n').enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let stand_in = if line.is_empty() {
                None
            } else {
                self.stand_in(line)
            };
            match stand_in {
                Some(stand_in) => out.push(stand_in),
                None => out.push_str(line),
            }
        }
    }

    /// `node` with stand-ins for what's written as it is. `None` if it has none.
    pub fn mask(&mut self, node: &Node, write: &Write) -> Option<Node> {
        if node.kind == NodeKind::CodeBlock {
            return None;
        }
        let is_atom = node.kind.is_inline() && node.text.is_none();
        if is_atom && node.kind != NodeKind::HardBreak {
            let source = node.attrs.get("source").and_then(Value::as_str);
            return (!node.marks.is_empty() || source.is_some_and(is_template)).then(|| {
                let mut text = String::new();
                self.stand_in_lines(&(write.atom)(node), &mut text);
                Node::text(text, node.marks.clone())
            });
        }
        if let Some(text) = &node.text {
            if !node.marks.iter().any(|mark| mark.kind == MarkKind::Code) {
                let masked = self.mask_text(text, write.length);
                return masked.map(|text| Node::text(text, node.marks.clone()));
            }
            // Formatting has to go around code, as there's none inside of it.
            let plain = !text.contains('`') && text.trim() == &**text;
            if plain && node.marks.len() == 1 {
                return None;
            }
            let stand_in = self.stand_in(&code_span(text))?;
            let marks = node.marks.iter().filter(|mark| mark.kind != MarkKind::Code);
            return Some(Node::text(stand_in.to_string(), marks.cloned().collect()));
        }
        let mut masked: Option<Node> = None;
        for (index, child) in node.content.iter().enumerate() {
            let next = node.content.get(index + 1).map(Arc::as_ref);
            let before = index.checked_sub(1).map(|index| &node.content[index]);
            let link = |node: &Node| {
                node.marks
                    .iter()
                    .find(|mark| mark.kind == MarkKind::Link)
                    .cloned()
            };
            let alone = [before.map(Arc::as_ref), next]
                .into_iter()
                .flatten()
                .all(|other| link(other) != link(child));
            let address = if alone {
                (write.address)(child, next)
            } else {
                None
            };
            let address = address
                .and_then(|address| self.stand_in(&address))
                .map(|text| {
                    let marks = child
                        .marks
                        .iter()
                        .filter(|mark| mark.kind != MarkKind::Link);
                    Node::text(text.to_string(), marks.cloned().collect())
                });
            if let Some(child) = address.or_else(|| self.mask(child, write)) {
                masked.get_or_insert_with(|| node.clone()).content[index] = Arc::new(child);
            }
        }
        masked
    }

    fn mask_text(&mut self, text: &str, length: &dyn Fn(&str) -> Option<usize>) -> Option<String> {
        let special = |ch| matches!(ch, '\\' | '{' | '}') || is_stand_in(ch);
        let mut out = String::new();
        let mut at = 0;
        let mut found = false;
        while let Some(next) = text[at..].find(special).map(|next| at + next) {
            out.push_str(&text[at..next]);
            let rest = &text[next..];
            let first = rest.chars().next().unwrap_or_default();
            let own = is_stand_in(first).then_some(first.len_utf8());
            match own.or_else(|| length(rest)) {
                Some(length) => {
                    self.stand_in_lines(&rest[..length], &mut out);
                    found = true;
                    at = next + length;
                }
                None => {
                    out.push(first);
                    at = next + first.len_utf8();
                }
            }
        }
        out.push_str(&text[at..]);
        found.then_some(out)
    }

    fn source(&self, ch: char) -> Option<&str> {
        self.0.get(index(ch)?).map(String::as_str)
    }

    pub fn unmask(&self, text: String) -> String {
        if self.0.is_empty() || !text.contains(is_stand_in) {
            return text;
        }
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match self.source(ch) {
                Some(source) => out.push_str(source),
                None => out.push(ch),
            }
        }
        out
    }

    /// The parts of `text`, and whether each is a source.
    pub fn split<'a>(&'a self, text: &'a str) -> Vec<(&'a str, bool)> {
        let mut parts = Vec::new();
        let mut from = 0;
        for (at, ch) in text.char_indices() {
            if let Some(source) = self.source(ch) {
                if from < at {
                    parts.push((&text[from..at], false));
                }
                parts.push((source, true));
                from = at + ch.len_utf8();
            }
        }
        if from < text.len() {
            parts.push((&text[from..], false));
        }
        parts
    }
}

/// Whether a source in `masked` goes on over several lines. Each of them has to
/// be indented like the list item it's in.
pub(super) fn has_wrapped_source(masked: &str) -> bool {
    js_re!(r"[\u{100000}-\u{10FFFD}]\n+[\u{100000}-\u{10FFFD}]").is_match(masked)
}
