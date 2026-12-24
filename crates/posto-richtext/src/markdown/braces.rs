//! Braces in MDX text. `{…}` is an expression and `\{` a plain brace, so the
//! document holds the source of both as text, and saving writes it as it is.
//! TypeScript drops the backslash, which makes an expression of the text
//! after it, and escapes markdown inside of expressions, which breaks them.

use super::entities::map_text;
use super::js::{is_js_space, js_re};
use super::marked::{Level, Lexer, Token, TokenizerExtension};
use crate::model::Node;
use std::ops::Range;

/// The length of the expression `src` starts with.
fn expression_length(src: &str) -> Option<usize> {
    // Text in an element, such as "don't", can look like an open string.
    balanced(src, true).or_else(|| balanced(src, false))
}

/// The length of the balanced `{…}` at the start of `src`, leaving out braces
/// in strings and comments if `code`.
fn balanced(src: &str, code: bool) -> Option<usize> {
    if !src.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    // The depths at which a template string goes on after its `${…}`.
    let mut templates: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < src.len() {
        let rest = &src[at..];
        let skipped = if code {
            skip_string_or_comment(rest)
        } else {
            None
        };
        if let Some(length) = skipped {
            at += length;
            continue;
        }
        match rest.as_bytes()[0] {
            b'`' if code => {
                let (length, open) = template(&rest[1..])?;
                at += 1 + length;
                if open {
                    templates.push(depth);
                    depth += 1;
                }
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
                if templates.last() == Some(&depth) {
                    templates.pop();
                    let (length, open) = template(&rest[1..])?;
                    at += 1 + length;
                    if open {
                        templates.push(depth);
                        depth += 1;
                    }
                    continue;
                }
            }
            _ => {}
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn skip_string_or_comment(src: &str) -> Option<usize> {
    let pattern = js_re!(
        r#"^(?:"(?:[^"\\\n]|\\[\s\S])*"|'(?:[^'\\\n]|\\[\s\S])*'|/\*[\s\S]*?\*/|//[^\n]*\n)"#
    );
    matches!(src.as_bytes().first(), Some(b'"' | b'\'' | b'/'))
        .then(|| pattern.find(src).map(|found| found.end()))?
}

/// How far a template string goes on from inside it, and whether that's to
/// a `${` rather than to its end.
fn template(src: &str) -> Option<(usize, bool)> {
    let found = js_re!(r"^(?:[^`\\$]|\\[\s\S]|\$(?:[^{`\\$]|\b|\B))*?(?:`|\$\{)").find(src)?;
    Some((found.end(), found.as_str().ends_with('{')))
}

/// The length of the expression at the start of `src` if it's a block of its
/// own, with nothing after it on the line.
pub(super) fn block_expression_length(src: &str) -> Option<usize> {
    let length = expression_length(src)?;
    let line = src[length..].split('\n').next().unwrap_or("");
    line.chars().all(is_js_space).then_some(length)
}

/// The length of the escaped brace or expression that `text` starts with.
fn source_length(text: &str) -> Option<usize> {
    let slashes = text.len() - text.trim_start_matches('\\').len();
    match text.as_bytes().get(slashes)? {
        b'{' | b'}' if slashes % 2 == 1 => Some(slashes + 1),
        // Only the backslashes are escaped.
        b'{' | b'}' if slashes > 0 => Some(slashes),
        b'{' => expression_length(text),
        _ => None,
    }
}

/// Reads escaped braces and expressions as text.
pub(super) struct MdxBraces;

impl TokenizerExtension for MdxBraces {
    fn name(&self) -> &str {
        "mdxBraces"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        js_re!(r"\\*[{}]")
            .find_iter(src)
            .map(|found| found.start())
            .find(|&at| source_length(&src[at..]).is_some())
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let raw = &src[..source_length(src)?];
        Some(Token {
            kind: "mdxBraces".into(),
            raw: raw.into(),
            text: Some(raw.into()),
            ..Token::default()
        })
    }
    fn verbatim(&self, src: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        let mut at = 0;
        while let Some(found) = js_re!(r"\\[\\`{}]|\{|`+").find_at(src, at) {
            at = found.end();
            if found.as_str() == "{" {
                if let Some(length) = expression_length(&src[found.start()..]) {
                    at = found.start() + length;
                    ranges.push(found.start()..at);
                }
            } else if found.as_str().starts_with('`') {
                // Braces in code aren't expressions.
                let end = js_re!("`+")
                    .find_iter(&src[at..])
                    .find(|end| end.len() == found.len());
                at += end.map_or(0, |end| end.end());
            }
        }
        ranges
    }
}

/// Whether an expression in `masked` goes on over several lines. MDX takes
/// those only if every line is indented like the list item it's in.
pub(super) fn has_wrapped_source(masked: &str) -> bool {
    js_re!(r"[\u{100000}-\u{10FFFD}]\n[\u{100000}-\u{10FFFD}]").is_match(masked)
}

/// The sources taken out of a document while it's written.
#[derive(Default)]
pub(super) struct Sources(Vec<String>);

impl Sources {
    /// `doc` with placeholders for escaped braces and expressions.
    pub(super) fn mask(&mut self, doc: &Node) -> Option<Node> {
        map_text(doc, &mut |text| {
            let mut out = String::new();
            let mut rest = text;
            while let Some(ch) = rest.chars().next() {
                let length = source_length(rest).unwrap_or(0);
                if length == 0 {
                    out.push(ch);
                    rest = &rest[ch.len_utf8()..];
                    continue;
                }
                // Line breaks stay, for the lines after them to be indented.
                for (index, line) in rest[..length].split('\n').enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    match placeholder(self.0.len()) {
                        Some(stand_in) if !line.is_empty() => {
                            out.push(stand_in);
                            self.0.push(line.to_string());
                        }
                        _ => out.push_str(line),
                    }
                }
                rest = &rest[length..];
            }
            (out != text).then_some(out)
        })
    }

    pub(super) fn unmask(&self, markdown: String) -> String {
        if self.0.is_empty() {
            return markdown;
        }
        let mut out = String::with_capacity(markdown.len());
        for ch in markdown.chars() {
            let index = (ch as usize).checked_sub(FIRST_PLACEHOLDER as usize);
            match index.and_then(|index| self.0.get(index)) {
                Some(source) => out.push_str(source),
                None => out.push(ch),
            }
        }
        out
    }
}

/// Entities use the private characters before these.
const FIRST_PLACEHOLDER: u32 = 0x10_0000;

fn placeholder(index: usize) -> Option<char> {
    let index = u32::try_from(index).ok().filter(|index| *index < 0xFFFE)?;
    char::from_u32(FIRST_PLACEHOLDER + index)
}
