//! Whether Posto can write a body's blocks anew without changing what they are.
//!
//! Saving only does that to a block when an edit can't be made in its source,
//! and then changes it in many harmless ways: `*` bullets become `-`,
//! reference links become inline ones. To tell those from real losses, the
//! Markdown from before and after is reduced to what it says: the structure,
//! the text, addresses, formatting and code. Syntax that belongs to other tools
//! is text to Posto, so a character that gets an escape it didn't have counts
//! as a change too, unless it's one that only formats text.

use super::extensions::MdxComponentData;
use super::js::is_js_space;
use super::marked::{Lexer, TableCell, Token};
use super::{serialize_with, BodySyntax, Original};
use crate::model::check_content;
use posto_core::seo::head::decode_html;
use std::collections::BTreeSet;

/// The first place in a body that would change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// Its line, from 1.
    pub line: usize,
    /// The Markdown on it.
    pub source: String,
}

/// The outcome of loading a body and writing all of it anew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoundTrip {
    /// What the editor would save.
    pub output: String,
    /// The output equals the input, ignoring trailing white space.
    pub unchanged: bool,
    /// The output reads differently from the input, or the editor's document
    /// is invalid.
    pub loses_content: bool,
    /// Human-readable notes on what changed, empty when nothing is lost.
    pub reasons: Vec<String>,
}

/// Loads `markdown` and writes all of it anew.
pub fn round_trip(markdown: &str, syntax: &BodySyntax) -> RoundTrip {
    let (doc, original) = Original::read(markdown, syntax);
    let doc = super::ensure_trailing_paragraph(&doc);
    let output = serialize_with(&doc, syntax, original.style());
    let mut reasons = Vec::new();
    if let Err(error) = check_content(&doc) {
        reasons.push(format!("the editor's document is invalid: {}", error.0));
    }
    reasons.extend(
        original
            .loss()
            .map(|loss| format!("line {} changes: {:?}", loss.line, loss.source)),
    );
    RoundTrip {
        unchanged: output.trim_end() == markdown.trim_end(),
        output,
        loses_content: !reasons.is_empty(),
        reasons,
    }
}

/// Where `after` stops saying what a block did: the text that comes just before
/// that.
pub(super) fn difference(before: &Token, after: &str, lexer: &mut Lexer) -> Option<String> {
    let outline = |tokens: &[Token]| {
        let mut out = Outline::default();
        out.blocks(tokens);
        out.space();
        out.parts
    };
    let before = outline(std::slice::from_ref(before));
    let after = outline(&lexer.lex(after));
    let same = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a.is_kept_by(b))
        .count();
    if same == before.len() && same == after.len() {
        return None;
    }
    let text = before[..(same + 1).min(before.len())].iter().rev();
    let text = text.map_while(|part| match part {
        Part::Char { ch, .. } if *ch != ' ' => Some(*ch),
        _ => None,
    });
    let text: Vec<char> = text.collect();
    Some(text.into_iter().rev().collect())
}

/// Something a block says. How it's formatted goes with each character, as
/// there are several ways to put formatting inside of other formatting.
#[derive(Debug)]
enum Part {
    Char {
        ch: char,
        escaped: bool,
        formats: String,
    },
    Other(String),
}

impl Part {
    fn is_kept_by(&self, after: &Part) -> bool {
        match (self, after) {
            (
                Part::Char {
                    ch,
                    escaped,
                    formats,
                },
                Part::Char {
                    ch: other,
                    escaped: now,
                    formats: others,
                },
            ) => {
                let same = ch == other && (*ch == ' ' || formats == others);
                same && (*escaped || !now || "*_~`".contains(*ch))
            }
            (Part::Other(before), Part::Other(after)) => before == after,
            _ => false,
        }
    }

    fn is_space(&self) -> bool {
        matches!(self, Part::Char { ch: ' ', .. })
    }
}

#[derive(Default)]
struct Outline {
    parts: Vec<Part>,
    formats: BTreeSet<String>,
}

impl Outline {
    /// Leaves out the space at the end of a text.
    fn space(&mut self) {
        if self.parts.last().is_some_and(Part::is_space) {
            self.parts.pop();
        }
    }

    /// The start or end of a block.
    fn block(&mut self, what: impl Into<String>) {
        self.space();
        self.parts.push(Part::Other(what.into()));
    }

    /// Something in a text.
    fn inline(&mut self, what: String) {
        let formats: Vec<_> = self.formats.iter().cloned().collect();
        self.parts
            .push(Part::Other(format!("{what} {}", formats.join(" "))));
    }

    /// Text as it's shown: with its entities read, and runs of white space as
    /// one space.
    fn text(&mut self, text: &str, escaped: bool) {
        let formats: Vec<_> = self.formats.iter().cloned().collect();
        let formats = formats.join(" ");
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let entity = (first == '&')
                .then(|| rest.find(';').filter(|end| *end < 33))
                .flatten()
                .map(|end| (end + 1, decode_html(&rest[..=end])))
                .filter(|(length, decoded)| *decoded != rest[..*length]);
            let is_entity = entity.is_some();
            let (length, decoded) = entity.unwrap_or_else(|| (first.len_utf8(), first.to_string()));
            for ch in decoded.chars() {
                if !is_js_space(ch) || ch == '\u{a0}' {
                    self.parts.push(Part::Char {
                        ch,
                        // Only what's special is worth writing as an entity.
                        escaped: escaped || is_entity && ch.is_ascii(),
                        formats: formats.clone(),
                    });
                } else if !matches!(self.parts.last(), None | Some(Part::Other(_)))
                    && !self.parts.last().is_some_and(Part::is_space)
                {
                    self.parts.push(Part::Char {
                        ch: ' ',
                        escaped: false,
                        formats: String::new(),
                    });
                }
            }
            rest = &rest[length..];
        }
    }

    fn formatted(&mut self, format: String, children: &[Token]) {
        let added = self.formats.insert(format.clone());
        self.inlines(children);
        if added {
            self.formats.remove(&format);
        }
    }

    fn blocks(&mut self, tokens: &[Token]) {
        for token in tokens {
            let children = token.tokens.as_deref().unwrap_or(&[]);
            match token.kind.as_str() {
                // A task's checkbox is shown with its item.
                "space" | "def" | "checkbox" => {}
                "paragraph" | "text" => {
                    self.space();
                    let start = self.parts.len();
                    self.block("paragraph");
                    if token.tokens.is_some() {
                        self.inlines(children);
                    } else {
                        self.text(token.text.as_deref().unwrap_or(""), false);
                    }
                    self.space();
                    let blank = |part: &Part| {
                        matches!(
                            part,
                            Part::Char {
                                ch: ' ' | '\u{a0}',
                                ..
                            }
                        )
                    };
                    if self.parts[start + 1..].iter().all(blank) {
                        self.parts.truncate(start);
                    }
                    // Alone in a paragraph, an image is a block.
                    if let [_, Part::Other(image)] = &self.parts[start..] {
                        if image.starts_with("image ") {
                            self.parts.remove(start);
                        }
                    }
                }
                "heading" => {
                    self.block(format!("heading {}", token.depth.unwrap_or(1)));
                    self.inlines(children);
                }
                "code" => {
                    let lang = token.lang.as_deref().unwrap_or("");
                    let text = token.text.as_deref().unwrap_or("");
                    self.block(format!("code {lang} {text:?}"));
                }
                "blockquote" => {
                    self.block("blockquote");
                    self.blocks(children);
                    self.block("end");
                }
                "list" => {
                    let kind = match token.ordered {
                        Some(true) => format!("ordered {}", token.start.unwrap_or(1)),
                        _ => "bullet".into(),
                    };
                    self.block(format!("list {kind}"));
                    for item in token.items.as_deref().unwrap_or(&[]) {
                        self.block(format!("item {:?}", item.checked));
                        self.blocks(item.tokens.as_deref().unwrap_or(&[]));
                    }
                    self.block("end");
                }
                "hr" => self.block("rule"),
                "table" => {
                    let header = token.header.as_deref().unwrap_or(&[]);
                    let rows = token.rows.iter().flatten().map(Vec::as_slice);
                    for row in std::iter::once(header).chain(rows) {
                        self.block("row");
                        self.cells(row);
                    }
                }
                "blockImage" => {
                    self.space();
                    self.image(token);
                }
                "mdxComponent" => {
                    let data = token.custom.as_ref();
                    let data = data.and_then(|data| data.downcast_ref::<MdxComponentData>());
                    let name = data.map_or("", |data| &data.block.name);
                    let verbatim = data.and_then(|data| data.verbatim.as_deref());
                    self.block(format!("component {name} {verbatim:?}"));
                    for blocks in &token.nested {
                        self.blocks(blocks);
                    }
                    self.block("end");
                }
                kind => self.block(format!("{kind} {:?}", token.raw.trim())),
            }
        }
    }

    fn cells(&mut self, cells: &[TableCell]) {
        for cell in cells {
            self.block("cell");
            self.inlines(&cell.tokens);
        }
    }

    fn image(&mut self, token: &Token) {
        self.inline(format!(
            "image {} {:?} {:?}",
            token.href.as_deref().unwrap_or(""),
            token.title.as_deref().unwrap_or(""),
            token.text.as_deref().unwrap_or("").replace('\\', "")
        ));
    }

    fn inlines(&mut self, tokens: &[Token]) {
        for token in tokens {
            let children = token.tokens.as_deref().unwrap_or(&[]);
            match token.kind.as_str() {
                "text" if !children.is_empty() => self.inlines(children),
                "text" => self.text(token.text.as_deref().unwrap_or(&token.raw), false),
                "escape" => self.text(token.text.as_deref().unwrap_or(""), true),
                "br" => self.text("\n", false),
                "checkbox" => {}
                "strong" | "em" | "del" => self.formatted(token.kind.clone(), children),
                "codespan" => self.inline(format!("code {:?}", token.text)),
                "link" => {
                    let (href, title) = (token.href.as_deref(), token.title.as_deref());
                    let (href, title) = (href.unwrap_or(""), title.unwrap_or(""));
                    self.formatted(format!("link {href:?} {title:?}"), children);
                }
                "image" => self.image(token),
                kind => self.inline(format!("{kind} {:?}", token.raw)),
            }
        }
    }
}
