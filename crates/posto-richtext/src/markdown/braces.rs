//! Braces in MDX text. `{…}` is an expression and `\{` a plain brace, so the
//! document holds the source of both as text, and saving writes it as it is.
//! TypeScript drops the backslash, which makes an expression of the text
//! after it, and escapes markdown inside of expressions, which breaks them.

use super::js::{is_js_space, js_re};
use super::marked::{Level, Lexer, Token, TokenizerExtension};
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
pub(super) fn source_length(text: &str) -> Option<usize> {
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
