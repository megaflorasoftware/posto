//! Whether loading a body into the editor and saving it again loses content.
//!
//! The editor rewrites markdown in many harmless ways (`*` bullets become
//! `-`, reference links become inline links, blank-line runs change). To
//! tell those from real losses, both the original and the saved markdown are
//! lexed with `marked`, plus footnotes and MDX expressions, and reduced to what a reader sees: block
//! structure, text after entity decoding with white space collapsed, link
//! and image targets, formatting, code and raw HTML. If the two differ, or
//! the editor's document breaks the schema (TipTap then fails on the first
//! edit nearby), the body would lose content.

use super::braces::MdxBraces;
use super::extensions::Footnote;
use super::js::is_js_space;
use super::marked::{Lexer, TableCell, Token, TokenizerExtension};
use super::{ensure_trailing_paragraph, parse, serialize_with, BodySyntax, Style};
use crate::model::check;
use posto_core::seo::head::decode_html;
use std::sync::Arc;

/// The outcome of loading a body and saving it unchanged.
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

/// Loads `markdown` the way the editor does and saves it again.
pub fn round_trip(markdown: &str, syntax: BodySyntax) -> RoundTrip {
    let doc = parse(markdown, syntax);
    let mut reasons = Vec::new();
    if let Err(error) = check(&doc) {
        reasons.push(format!("the editor's document is invalid: {}", error.0));
    }
    let style = Style::of(markdown);
    let output = serialize_with(&ensure_trailing_paragraph(&doc), syntax, &style);
    let unchanged = output.trim_end() == markdown.trim_end();
    if !unchanged {
        let before = outline(markdown, syntax);
        let after = outline(&output, syntax);
        if before != after {
            let at = before
                .iter()
                .zip(&after)
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| before.len().min(after.len()));
            let show =
                |lines: &[String]| lines.get(at).cloned().unwrap_or_else(|| "(nothing)".into());
            reasons.push(format!(
                "content changes: {} becomes {}",
                show(&before),
                show(&after)
            ));
        }
    }
    RoundTrip {
        output,
        unchanged,
        loses_content: !reasons.is_empty(),
        reasons,
    }
}

/// Shorthand for `round_trip(markdown, syntax).loses_content`.
pub fn would_lose_content(markdown: &str, syntax: BodySyntax) -> bool {
    round_trip(markdown, syntax).loses_content
}

/// What a reader sees, one line per block or inline element.
fn outline(markdown: &str, syntax: BodySyntax) -> Vec<String> {
    let mut extensions: Vec<Arc<dyn TokenizerExtension>> = vec![Arc::new(Footnote)];
    if syntax.is_mdx() {
        extensions.push(Arc::new(MdxBraces));
    }
    let mut lexer = {
        let mut lexer = Lexer::new(extensions);
        lexer.templates = syntax.templates;
        lexer
    };
    let tokens = lexer.lex(markdown);
    let mut out = Vec::new();
    blocks(&tokens, 0, &mut out);
    out
}

fn pad(depth: usize) -> String {
    "  ".repeat(depth)
}

/// Text as rendered: entities decoded, white-space runs collapsed.
fn visible(text: &str) -> String {
    let decoded = decode_html(text);
    let mut out = String::with_capacity(decoded.len());
    let mut space = false;
    for ch in decoded.chars() {
        if is_js_space(ch) && ch != '\u{a0}' {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(ch);
        }
    }
    out
}

fn is_blank_paragraph(inline: &[String]) -> bool {
    inline.iter().all(|line| {
        line.strip_prefix("text ")
            .is_some_and(|text| text.chars().all(|ch| ch == '\u{a0}' || ch == ' '))
    })
}

fn blocks(tokens: &[Token], depth: usize, out: &mut Vec<String>) {
    for token in tokens {
        let children = token.tokens.as_deref().unwrap_or(&[]);
        match token.kind.as_str() {
            // A task's checkbox is shown with its item.
            "space" | "def" | "checkbox" => {}
            "paragraph" | "text" => {
                let inline = if token.tokens.is_some() {
                    inlines(children, depth + 1)
                } else {
                    text_lines(token.text.as_deref().unwrap_or(""), depth + 1)
                };
                if !is_blank_paragraph_lines(&inline, depth + 1) {
                    out.push(format!("{}paragraph", pad(depth)));
                    out.extend(inline);
                }
            }
            "heading" => {
                out.push(format!(
                    "{}heading {}",
                    pad(depth),
                    token.depth.unwrap_or(1)
                ));
                out.extend(inlines(children, depth + 1));
            }
            "code" => {
                let lang = token.lang.as_deref().unwrap_or("");
                out.push(format!("{}code {lang}", pad(depth)));
                out.push(format!(
                    "{}{:?}",
                    pad(depth + 1),
                    token.text.as_deref().unwrap_or("")
                ));
            }
            "blockquote" => {
                out.push(format!("{}blockquote", pad(depth)));
                blocks(children, depth + 1, out);
            }
            "list" => {
                let kind = if token.ordered == Some(true) {
                    format!("ordered {}", token.start.unwrap_or(1))
                } else {
                    "bullet".into()
                };
                out.push(format!("{}list {kind}", pad(depth)));
                for item in token.items.as_deref().unwrap_or(&[]) {
                    let task = match (item.task, item.checked) {
                        (Some(true), Some(true)) => " [x]",
                        (Some(true), _) => " [ ]",
                        _ => "",
                    };
                    out.push(format!("{}item{task}", pad(depth + 1)));
                    blocks(item.tokens.as_deref().unwrap_or(&[]), depth + 2, out);
                }
            }
            "hr" => out.push(format!("{}rule", pad(depth))),
            "html" => out.push(format!("{}html {:?}", pad(depth), token.raw.trim_end())),
            "table" => {
                out.push(format!("{}table", pad(depth)));
                let row = |cells: &[TableCell], out: &mut Vec<String>| {
                    out.push(format!("{}row", pad(depth + 1)));
                    for cell in cells {
                        out.push(format!("{}cell", pad(depth + 2)));
                        out.extend(inlines(&cell.tokens, depth + 3));
                    }
                };
                row(token.header.as_deref().unwrap_or(&[]), out);
                for cells in token.rows.as_deref().unwrap_or(&[]) {
                    row(cells, out);
                }
            }
            other => {
                out.push(format!("{}{other} {:?}", pad(depth), token.raw.trim_end()));
            }
        }
    }
}

fn is_blank_paragraph_lines(lines: &[String], depth: usize) -> bool {
    let prefix = pad(depth);
    let stripped: Vec<String> = lines
        .iter()
        .map(|line| line.strip_prefix(&prefix).unwrap_or(line).to_string())
        .collect();
    is_blank_paragraph(&stripped)
}

fn text_lines(text: &str, depth: usize) -> Vec<String> {
    let text = visible(text);
    if text.is_empty() {
        Vec::new()
    } else {
        vec![format!("{}text {text}", pad(depth))]
    }
}

/// Inline tokens as lines, with adjacent text merged.
fn inlines(tokens: &[Token], depth: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut Vec<String>| {
        out.extend(text_lines(text, depth));
        text.clear();
    };
    for token in tokens {
        let children = token.tokens.as_deref().unwrap_or(&[]);
        match token.kind.as_str() {
            "text" if token.tokens.as_ref().is_some_and(|t| !t.is_empty()) => {
                flush(&mut text, &mut out);
                out.extend(inlines(children, depth));
            }
            "text" | "escape" => text.push_str(token.text.as_deref().unwrap_or(&token.raw)),
            "br" => text.push('\n'),
            "checkbox" => {}
            _ => {
                flush(&mut text, &mut out);
                let line = |label: String| format!("{}{label}", pad(depth));
                match token.kind.as_str() {
                    "strong" | "em" | "del" => {
                        out.push(line(token.kind.clone()));
                        out.extend(inlines(children, depth + 1));
                    }
                    "codespan" => out.push(line(format!(
                        "code {:?}",
                        token.text.as_deref().unwrap_or("")
                    ))),
                    "link" => {
                        out.push(line(format!(
                            "link {} {:?}",
                            token.href.as_deref().unwrap_or(""),
                            token.title.as_deref().unwrap_or("")
                        )));
                        out.extend(inlines(children, depth + 1));
                    }
                    "image" => out.push(line(format!(
                        "image {} {:?} {:?}",
                        token.href.as_deref().unwrap_or(""),
                        token.title.as_deref().unwrap_or(""),
                        visible(token.text.as_deref().unwrap_or(""))
                    ))),
                    "html" => out.push(line(format!("html {:?}", token.raw))),
                    other => out.push(line(format!("{other} {:?}", token.raw))),
                }
            }
        }
    }
    flush(&mut text, &mut out);
    out
}
