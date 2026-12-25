//! MDX-specific parsing for the rich body editor: ESM import statements, JSX
//! component blocks, and the raw constructs we preserve verbatim (exports,
//! block-level expressions, inline JSX). Finding where markup ends in the
//! markdown is plain string scanning, tuned for how components are written in
//! content; statements that are found are read by the parser in `js::ast`.
//!
//! The TypeScript indexes strings in UTF-16 units; this port indexes bytes.
//! Every scanner stops only on ASCII delimiters, so each index it returns or
//! slices at is a character boundary, and the results are the same strings.

use crate::js::ast::ast::Statement;
use crate::js::ast::{string_value, Arena, Import, Module};
use crate::js::JsValue;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization as _;

/// The characters JavaScript's `\s` and `String.prototype.trim` treat as
/// white space. Rust's `char::is_whitespace` differs (it has U+0085 and lacks
/// U+FEFF), and these scanners must agree with the TypeScript.
pub(crate) fn is_js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's `\s` as a regex character class body.
pub(crate) const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// `text.trim()` in JavaScript.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// Builds a regex from a pattern written with `\s` meaning JavaScript white
/// space and `\w`/`\d`/`\b` meaning their ASCII forms, as in JavaScript.
pub(crate) fn js_regex(pattern: &str) -> Regex {
    let translated = js_pattern(pattern);
    match Regex::new(&translated) {
        Ok(re) => re,
        Err(error) => panic!("invalid built-in pattern {pattern:?}: {error}"),
    }
}

/// The translation `js_regex` applies, for patterns built at run time.
pub(crate) fn js_pattern(pattern: &str) -> String {
    // Character classes like `[\w$]` become `[[A-Za-z0-9_]$]`, which the regex
    // crate reads as a nested class union, so they keep their meaning.
    let class = format!("[{JS_SPACE}]");
    pattern
        .replace(r"[\s\S]", "(?s:.)")
        .replace(r"\s", &class)
        .replace(r"\w", "[A-Za-z0-9_]")
        .replace(r"\d", "[0-9]")
        .replace(r"\b", r"(?-u:\b)")
}

macro_rules! js_re {
    ($pattern:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| js_regex($pattern));
        &*RE
    }};
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MdxPropKind {
    String,
    Expression,
    Boolean,
    Spread,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdxProp {
    pub name: String,
    /// Raw value text: unquoted for strings, brace-inner for expressions.
    pub value: String,
    pub kind: MdxPropKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsxBlock {
    pub raw: String,
    pub name: String,
    /// Text between the component name and the tag close, verbatim.
    pub props_source: String,
    /// Verbatim children source, or `None` for self-closing tags.
    pub children: Option<String>,
}

/// Scans `{…}` starting at `i` (which must be `{`), respecting strings and
/// block comments.
/// Returns the index just past the closing brace.
pub fn scan_braces(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0i64;
    let mut quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let ch = bytes[i];
        if let Some(q) = quote {
            // Skipping one byte after a backslash skips an ASCII character
            // whole; a multi-byte character's remaining bytes are never
            // delimiters, so they pass through like the rest of the string.
            if ch == b'\\' {
                i += 1;
            } else if ch == q {
                quote = None;
            }
        } else if ch == b'"' || ch == b'\'' || ch == b'`' {
            quote = Some(ch);
        } else if bytes[i..].starts_with(b"/*") {
            i += 2 + src[i + 2..].find("*/")? + 1;
        } else if ch == b'{' {
            depth += 1;
        } else if ch == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NamePattern {
    /// `^<([A-Z][\w.]*)`
    Component,
    /// `^<([A-Za-z_:][A-Za-z0-9_.:-]*)(?=[\s/>])`
    AnyTag,
}

/// The tag name at the start of `src` (after `<`), and the length of the
/// matched `<Name`.
fn match_name(src: &str, pattern: NamePattern) -> Option<(&str, usize)> {
    let bytes = src.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let first = *bytes.get(1)?;
    let first_ok = match pattern {
        NamePattern::Component => first.is_ascii_uppercase(),
        NamePattern::AnyTag => first.is_ascii_alphabetic() || first == b'_' || first == b':',
    };
    if !first_ok {
        return None;
    }
    let mut end = 2;
    while let Some(&ch) = bytes.get(end) {
        let ok = match pattern {
            NamePattern::Component => ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'.',
            NamePattern::AnyTag => {
                ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.' | b':' | b'-')
            }
        };
        if !ok {
            break;
        }
        end += 1;
    }
    // `<https://x.com/>` is an address.
    let is_address = bytes[end - 1] == b':';
    if pattern == NamePattern::AnyTag && (is_address || !followed_by_tag_end(src, end)) {
        return None;
    }
    Some((&src[1..end], end))
}

/// The `(?=[\s/>])` lookahead.
fn followed_by_tag_end(src: &str, at: usize) -> bool {
    match src[at..].chars().next() {
        Some(ch) => ch == '/' || ch == '>' || is_js_space(ch),
        None => false,
    }
}

struct OpenTag {
    end: usize,
    self_closing: bool,
    name: String,
    props_source: String,
}

/// Scans an opening tag from `<Name`; `None` if it never closes.
fn scan_open_tag_with(src: &str, pattern: NamePattern) -> Option<OpenTag> {
    let (name, name_len) = match_name(src, pattern)?;
    let bytes = src.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = name_len;
    while i < bytes.len() {
        let ch = bytes[i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == b'"' || ch == b'\'' {
            quote = Some(ch);
        } else if ch == b'{' {
            i = scan_braces(src, i)? - 1;
        } else if ch == b'>' {
            let self_closing = bytes[i - 1] == b'/';
            let props_end = if self_closing { i - 1 } else { i };
            return Some(OpenTag {
                end: i + 1,
                self_closing,
                name: name.to_string(),
                props_source: src[name_len..props_end].to_string(),
            });
        }
        i += 1;
    }
    None
}

/// Skips JavaScript white space from `at`.
fn skip_js_space(src: &str, mut at: usize) -> usize {
    for ch in src[at..].chars() {
        if !is_js_space(ch) {
            break;
        }
        at += ch.len_utf8();
    }
    at
}

/// Scans a full JSX element (`<Name …/>` or `<Name …>…</Name>`) at the start
/// of `src`, tracking nesting of same-named tags inside the children.
fn scan_element_with(src: &str, pattern: NamePattern) -> Option<JsxBlock> {
    let open = scan_open_tag_with(src, pattern)?;
    if open.self_closing {
        return Some(JsxBlock {
            raw: src[..open.end].to_string(),
            name: open.name,
            props_source: open.props_source,
            children: None,
        });
    }
    // Stands in for the TypeScript's `<Name(?=[\s/>])|</Name\s*>` global regex.
    let name = open.name.as_str();
    let mut position = open.end;
    let mut depth = 1;
    while let Some(offset) = src[position..].find('<') {
        let at = position + offset;
        let rest = &src[at..];
        if let Some(after) = rest
            .strip_prefix("</")
            .and_then(|tail| tail.strip_prefix(name))
        {
            let name_end = src.len() - after.len();
            let close_at = skip_js_space(src, name_end);
            if src.as_bytes().get(close_at) == Some(&b'>') {
                depth -= 1;
                if depth == 0 {
                    return Some(JsxBlock {
                        raw: src[..close_at + 1].to_string(),
                        name: open.name.clone(),
                        props_source: open.props_source,
                        children: Some(src[open.end..at].to_string()),
                    });
                }
                position = close_at + 1;
                continue;
            }
        } else if let Some(after) = rest[1..].strip_prefix(name) {
            let name_end = src.len() - after.len();
            if followed_by_tag_end(src, name_end) {
                match scan_open_tag_with(rest, pattern) {
                    Some(inner) => {
                        if !inner.self_closing {
                            depth += 1;
                        }
                        position = at + inner.end;
                    }
                    None => position = name_end,
                }
                continue;
            }
        }
        position = at + 1;
    }
    None
}

pub fn scan_jsx_block(src: &str) -> Option<JsxBlock> {
    scan_element_with(src, NamePattern::Component)
}

/// HTML elements with no closing tag, per the HTML spec.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn is_void_element(name: &str) -> bool {
    VOID_ELEMENTS.contains(&name.to_ascii_lowercase().as_str())
}

/// `^<\/([A-Za-z_:][A-Za-z0-9_.:-]*)\s*>`: the closing tag's name and length.
fn match_close_tag(rest: &str) -> Option<(&str, usize)> {
    let tail = rest.strip_prefix("</")?;
    let bytes = tail.as_bytes();
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b':') {
        return None;
    }
    let mut end = 1;
    while let Some(&ch) = bytes.get(end) {
        if !(ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'.' | b':' | b'-')) {
            break;
        }
        end += 1;
    }
    let close_at = skip_js_space(tail, end);
    if bytes.get(close_at) != Some(&b'>') {
        return None;
    }
    Some((&tail[..end], close_at + 1 + 2))
}

/// Scans a complete arbitrary HTML/XML element while requiring every nested
/// non-void element to close in the correct order.
fn scan_arbitrary_element(src: &str) -> Option<JsxBlock> {
    let open = scan_open_tag_with(src, NamePattern::AnyTag)?;
    if open.self_closing || is_void_element(&open.name) {
        return Some(JsxBlock {
            raw: src[..open.end].to_string(),
            name: open.name,
            props_source: open.props_source,
            children: None,
        });
    }

    let mut stack = vec![open.name.clone()];
    let mut position = open.end;
    while position < src.len() {
        let tag_start = position + src[position..].find('<')?;
        let rest = &src[tag_start..];

        if rest.starts_with("<!--") {
            let comment_end = tag_start + 4 + src[tag_start + 4..].find("-->")?;
            position = comment_end + 3;
            continue;
        }

        if let Some((name, len)) = match_close_tag(rest) {
            if stack.last().map(String::as_str) != Some(name) {
                return None;
            }
            stack.pop();
            position = tag_start + len;
            if stack.is_empty() {
                return Some(JsxBlock {
                    raw: src[..position].to_string(),
                    name: open.name,
                    props_source: open.props_source,
                    children: Some(src[open.end..tag_start].to_string()),
                });
            }
            continue;
        }

        let Some(nested) = scan_open_tag_with(rest, NamePattern::AnyTag) else {
            position = tag_start + 1;
            continue;
        };
        if !nested.self_closing && !is_void_element(&nested.name) {
            stack.push(nested.name);
        }
        position = tag_start + nested.end;
    }
    None
}

/// Like `scan_jsx_block`, but also matches arbitrary HTML/XML elements.
pub fn scan_any_element(src: &str) -> Option<JsxBlock> {
    scan_arbitrary_element(src)
}

/// Elements that read as standalone blocks when they open a line; anything
/// else (`<kbd>`, `<abbr>`, …) stays inline even at a line start, matching how
/// CommonMark distinguishes HTML blocks from inline HTML.
pub const BLOCK_HTML_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "audio",
    "blockquote",
    "details",
    "dialog",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "iframe",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "script",
    "section",
    "style",
    "table",
    "ul",
    "video",
];

/// `BLOCK_HTML_TAGS.has(name)`: exact, case-sensitive, as the set lookup is.
pub fn is_block_html_tag(name: &str) -> bool {
    BLOCK_HTML_TAGS.contains(&name)
}

/// Scans an arbitrary HTML/XML element at the start of `src`: paired tags
/// (with nesting), self-closing tags, and HTML void elements without a slash.
pub fn scan_html_element(src: &str) -> Option<JsxBlock> {
    scan_arbitrary_element(src)
}

/// Value of a tag's `slot="…"` attribute, or `None` when absent or dynamic.
pub fn slot_attr(props_source: &str) -> Option<String> {
    let re = js_re!(r#"(?:^|\s)slot\s*=\s*(?:"([^"]*)"|'([^']*)')"#);
    let caps = re.captures(props_source)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str().to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotPieceKind {
    Markdown,
    Raw,
}

/// One extractable chunk of a named slot's content. `Markdown` pieces are
/// editable rich content (Fragment innards, or a component element that
/// carries the slot attribute itself); `Raw` pieces are HTML elements with a
/// slot attribute, preserved verbatim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotPiece {
    pub kind: SlotPieceKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedSlot {
    pub name: String,
    pub pieces: Vec<SlotPiece>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotBuckets {
    /// Default-slot markdown source (everything not routed to a named slot).
    pub default_content: String,
    pub named: Vec<NamedSlot>,
}

impl SlotBuckets {
    fn bucket(&mut self, name: &str) -> &mut NamedSlot {
        let index = match self.named.iter().position(|slot| slot.name == name) {
            Some(index) => index,
            None => {
                self.named.push(NamedSlot {
                    name: name.to_string(),
                    pieces: Vec::new(),
                });
                self.named.len() - 1
            }
        };
        &mut self.named[index]
    }
}

/// Splits a component's children source into the default slot and named-slot
/// buckets. Top-level elements with a literal `slot="…"` attribute feed the
/// named buckets: `<Fragment slot="x">` contributes its children as markdown,
/// a capitalized component contributes its whole tag as markdown (it keeps its
/// slot prop), and a lowercase HTML element is preserved verbatim. Everything
/// else stays in the default flow.
pub fn split_slots(children: Option<&str>) -> SlotBuckets {
    let mut buckets = SlotBuckets::default();
    let Some(children) = children else {
        return buckets;
    };
    let mut i = 0;
    while i < children.len() {
        let Some(offset) = find_tag_start(&children[i..]) else {
            buckets.default_content.push_str(&children[i..]);
            break;
        };
        buckets.default_content.push_str(&children[i..i + offset]);
        i += offset;
        let element = scan_any_element(&children[i..]);
        let slot = element.as_ref().and_then(|el| slot_attr(&el.props_source));
        let (Some(element), Some(slot)) = (element.as_ref(), slot) else {
            // No slot attribute (or not a well-formed element): default flow.
            // A failed scan skips the `<`, which is one byte.
            let len = element.as_ref().map_or(1, |el| el.raw.len());
            buckets.default_content.push_str(&children[i..i + len]);
            i += len;
            continue;
        };
        let piece = if element.name == "Fragment" {
            SlotPiece {
                kind: SlotPieceKind::Markdown,
                text: element.children.clone().unwrap_or_default(),
            }
        } else if element.name.starts_with(|ch: char| ch.is_ascii_uppercase()) {
            SlotPiece {
                kind: SlotPieceKind::Markdown,
                text: element.raw.clone(),
            }
        } else {
            SlotPiece {
                kind: SlotPieceKind::Raw,
                text: element.raw.clone(),
            }
        };
        buckets.bucket(&slot).pieces.push(piece);
        i += element.raw.len();
    }
    buckets
}

/// `text.search(/<[A-Za-z]/)`.
fn find_tag_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    bytes
        .windows(2)
        .position(|pair| pair[0] == b'<' && pair[1].is_ascii_alphabetic())
}

/// Removes the common leading indentation from every non-empty line. Slot
/// children are usually written indented inside their component tag; markdown
/// would read 4+ spaces as a code block and keep `  <Tag>` lines out of block
/// tokenizers (which only match at line starts), so slot content is dedented
/// before tokenizing. Nested components dedent their own children in turn.
pub fn dedent(text: &str) -> String {
    let mut indent: Option<usize> = None;
    for line in text.split('\n') {
        if js_trim(line).is_empty() {
            continue;
        }
        let width = leading_blanks(line);
        indent = Some(indent.map_or(width, |current| current.min(width)));
    }
    let Some(indent) = indent.filter(|&indent| indent > 0) else {
        return text.to_string();
    };
    text.split('\n')
        .map(|line| {
            if js_trim(line).is_empty() {
                line
            } else {
                // Every counted line starts with at least `indent` spaces or
                // tabs, so this cuts on a character boundary.
                &line[indent..]
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn leading_blanks(line: &str) -> usize {
    line.bytes()
        .take_while(|&ch| ch == b' ' || ch == b'\t')
        .count()
}

/// Rebuilds a children string from per-slot sources (inline-chip editing).
/// Named content already shaped as a single element carrying its own
/// `slot="…"` attribute is kept as-is; anything else wraps in
/// `<Fragment slot="…">`. Returns `None` when every slot is empty.
/// `named` holds `(name, text)` pairs.
pub fn assemble_slot_children(default_content: &str, named: &[(String, String)]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if !js_trim(default_content).is_empty() {
        parts.push(default_content.to_string());
    }
    for (name, text) in named {
        let trimmed = js_trim(text);
        if trimmed.is_empty() {
            continue;
        }
        let whole_element = scan_any_element(trimmed).is_some_and(|el| {
            el.raw == trimmed && slot_attr(&el.props_source).as_deref() == Some(name.as_str())
        });
        if whole_element {
            parts.push(trimmed.to_string());
        } else {
            parts.push(format!("<Fragment slot=\"{name}\">{text}</Fragment>"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.concat())
    }
}

/// Parses a tag's props source into fields; `None` when it isn't form-safe.
pub fn parse_props(source: &str) -> Option<Vec<MdxProp>> {
    let mut props = Vec::new();
    let mut i = 0;
    while let Some(ch) = source[i..].chars().next() {
        if is_js_space(ch) {
            i += ch.len_utf8();
            continue;
        }
        if ch == '{' {
            let end = scan_braces(source, i)?;
            let inner = js_trim(&source[i + 1..end - 1]);
            if !inner.starts_with("...") {
                return None;
            }
            props.push(MdxProp {
                name: String::new(),
                value: inner.to_string(),
                kind: MdxPropKind::Spread,
            });
            i = end;
            continue;
        }
        let name = prop_name_len(&source[i..]);
        if name == 0 {
            return None;
        }
        let prop_name = source[i..i + name].to_string();
        i = skip_js_space(source, i + name);
        if source.as_bytes().get(i) != Some(&b'=') {
            props.push(MdxProp {
                name: prop_name,
                value: "true".into(),
                kind: MdxPropKind::Boolean,
            });
            continue;
        }
        i = skip_js_space(source, i + 1);
        match source.as_bytes().get(i) {
            Some(&quote @ (b'"' | b'\'')) => {
                let close = i + 1 + source[i + 1..].find(quote as char)?;
                props.push(MdxProp {
                    name: prop_name,
                    value: source[i + 1..close].to_string(),
                    kind: MdxPropKind::String,
                });
                i = close + 1;
            }
            Some(b'{') => {
                let end = scan_braces(source, i)?;
                props.push(MdxProp {
                    name: prop_name,
                    value: source[i + 1..end - 1].to_string(),
                    kind: MdxPropKind::Expression,
                });
                i = end;
            }
            _ => return None,
        }
    }
    Some(props)
}

/// Length of `^[A-Za-z_][\w:-]*`, or 0.
fn prop_name_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    match bytes.first() {
        Some(ch) if ch.is_ascii_alphabetic() || *ch == b'_' => {}
        _ => return 0,
    }
    1 + bytes[1..]
        .iter()
        .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b':' | b'-'))
        .count()
}

/// Whether JSX would read part of an attribute's text as an HTML entity.
fn has_entity(text: &str) -> bool {
    js_re!(r"&(?:#\d+|#[xX][0-9a-fA-F]+|[A-Za-z][A-Za-z0-9]*);").is_match(text)
}

/// Whether a component's prop can be written as a JSX attribute.
pub fn is_prop_name(name: &str) -> bool {
    !name.is_empty() && prop_name_len(name) == name.len()
}

fn serialize_prop(prop: &MdxProp) -> String {
    match prop.kind {
        MdxPropKind::Spread => format!("{{{}}}", prop.value),
        MdxPropKind::Boolean if prop.value == "true" => prop.name.clone(),
        MdxPropKind::Boolean => format!("{}={{{}}}", prop.name, prop.value),
        MdxPropKind::String if prop.value.contains('"') && prop.value.contains('\'') => {
            // Neither quote can be escaped in an attribute. In an expression
            // an HTML entity would no longer be one, so text with one keeps
            // its quotes and writes the inner ones as entities too.
            match has_entity(&prop.value) {
                true => format!("{}=\"{}\"", prop.name, prop.value.replace('"', "&quot;")),
                false => {
                    let text = JsValue::String(prop.value.clone()).stringify();
                    format!("{}={{{}}}", prop.name, text.unwrap_or_default())
                }
            }
        }
        MdxPropKind::String if prop.value.contains('"') => {
            format!("{}='{}'", prop.name, prop.value)
        }
        MdxPropKind::String => format!("{}=\"{}\"", prop.name, prop.value),
        MdxPropKind::Expression => format!("{}={{{}}}", prop.name, prop.value),
    }
}

/// Rebuilds a component's source after form edits.
pub fn serialize_jsx(name: &str, props: &[MdxProp], children: Option<&str>) -> String {
    let kept: Vec<String> = props
        .iter()
        .filter(|p| {
            matches!(p.kind, MdxPropKind::Boolean | MdxPropKind::Spread) || !p.value.is_empty()
        })
        .map(serialize_prop)
        .collect();
    let props_part = if kept.is_empty() {
        String::new()
    } else {
        format!(" {}", kept.join(" "))
    };
    match children {
        None => format!("<{name}{props_part} />"),
        Some(children) => format!("<{name}{props_part}>{children}</{name}>"),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportInfo {
    /// Imported bindings (default and named, using local alias names).
    pub names: Vec<String>,
    /// Module specifier, e.g. `../components/CaptionedImage.astro`.
    pub spec: Option<String>,
}

/// What an import statement binds. Empty for one that binds nothing, and for
/// one that can't be read.
pub fn import_bindings(statement: &str) -> Vec<Import> {
    let arena = Arena::default();
    // MDX has no types, but a file being converted might.
    Module::parse(&arena, "import.ts", statement).imports()
}

pub fn import_info(statement: &str) -> ImportInfo {
    let arena = Arena::default();
    let module = Module::parse(&arena, "import.ts", statement);
    let spec = module.program.body.iter().find_map(|statement| {
        let Statement::ImportDeclaration(import) = statement else {
            return None;
        };
        Some(string_value(&import.source))
    });
    ImportInfo {
        names: module.imports().into_iter().map(|i| i.local).collect(),
        spec,
    }
}

/// `/^import\s/`
fn starts_import(line: &str) -> bool {
    line.strip_prefix("import")
        .and_then(|rest| rest.chars().next())
        .is_some_and(is_js_space)
}

fn open_braces(statement: &str) -> bool {
    statement.matches('{').count() > statement.matches('}').count()
}

/// Whether source is import statements and nothing else but comments.
fn only_imports(source: &str) -> bool {
    let arena = Arena::default();
    let module = Module::parse(&arena, "import.ts", source);
    let mut statements = module.program.body.iter();
    module.valid && statements.all(|s| matches!(s, Statement::ImportDeclaration(_)))
}

/// The length of the import statement at the start of `source`, with the comments
/// below it. It can go on over several lines.
pub fn import_length(source: &str) -> usize {
    let lines: Vec<&str> = source.split('\n').collect();
    let end = import_end(&lines, 0);
    lines[..end].join("\n").len()
}

/// The line after the import statement that starts at `lines[start]`, and
/// after the comments below it: MDX only takes those next to a statement.
fn import_end(lines: &[&str], start: usize) -> usize {
    let blank = |line: &&str| js_trim(line).is_empty();
    let block = lines[start..].iter().position(blank);
    let block = block.map_or(lines.len(), |length| start + length);
    let mut found = None;
    for end in start + 1..=block {
        if end > start + 1 && starts_import(lines[end - 1]) {
            break;
        }
        if only_imports(&lines[start..end].join("\n")) {
            found = Some(end);
        }
    }
    found.unwrap_or_else(|| {
        // Not valid (yet): up to where the braces balance.
        let mut end = start + 1;
        while open_braces(&lines[start..end].join("\n")) && end < lines.len() {
            end += 1;
        }
        end
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadingImports {
    pub imports: Vec<String>,
    pub body: String,
}

/// Splits the leading import block from an MDX body: import statements (and
/// blank lines between them) up to the first other content. Mid-document
/// imports stay in the body; restricting to the leading block means fenced
/// code that happens to contain `import` lines is never touched.
pub fn split_leading_imports(markdown: &str) -> LeadingImports {
    let lines: Vec<&str> = markdown.split('\n').collect();
    let mut imports = Vec::new();
    let mut consumed = 0;
    let mut i = 0;
    while i < lines.len() {
        if js_trim(lines[i]).is_empty() {
            i += 1;
            continue;
        }
        if !starts_import(lines[i]) {
            break;
        }
        let end = import_end(&lines, i);
        imports.push(lines[i..end].join("\n"));
        consumed = end;
        i = end;
    }
    if imports.is_empty() {
        return LeadingImports {
            imports,
            body: markdown.to_string(),
        };
    }
    let body = lines[consumed..].join("\n");
    LeadingImports {
        imports,
        body: body.trim_start_matches('\n').to_string(),
    }
}

/// Relative module specifier importing `to_file` from `from_file`'s directory.
pub fn relative_import_path(from_file: &str, to_file: &str) -> String {
    let mut from: Vec<&str> = from_file.split('/').collect();
    from.pop();
    let to: Vec<&str> = to_file.split('/').collect();
    let mut common = 0;
    while common < from.len() && common + 1 < to.len() && from[common] == to[common] {
        common += 1;
    }
    let ups = from.len() - common;
    let down = to[common..].join("/");
    if ups == 0 {
        format!("./{down}")
    } else {
        format!("{}{down}", "../".repeat(ups))
    }
}

/// Component name for a file: `captioned-image.astro` → `CaptionedImage`.
/// Always a JavaScript identifier in ASCII that starts with a capital, which
/// is what makes a tag a component: `3d-card.astro` → `Component3dCard`.
pub fn component_name_from_file(file_name: &str) -> String {
    let base = js_re!(r"\.[^.]+$").replace(file_name, "");
    let mut name = String::new();
    for part in base.split(['-', '_', '.', ' ']) {
        // Accents come apart from their letters, and are dropped.
        let mut chars = part.nfkd().filter(char::is_ascii_alphanumeric);
        if let Some(first) = chars.next() {
            name.push(first.to_ascii_uppercase());
            name.extend(chars);
        }
    }
    if !name.starts_with(|first: char| first.is_ascii_uppercase()) {
        name.insert_str(0, "Component");
    }
    name
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AstroSlots {
    pub named: Vec<String>,
    pub has_default: bool,
}

/// The frontmatter of an Astro component, with the script captured. Only
/// white space and comments may come before it.
fn frontmatter_fence(source: &str) -> Option<regex::Captures<'_>> {
    js_re!(r"^(?:\s|<!--[\s\S]*?-->)*---([\s\S]*?)(?:^|\n)[ \t]*---").captures(source)
}

/// The frontmatter script of an Astro component.
pub fn astro_script(source: &str) -> Option<&str> {
    let script = frontmatter_fence(source)?.get(1)?;
    Some(script.as_str())
}

/// Slots declared in an Astro component's template: named slots in source
/// order, plus whether an unnamed (default) slot exists. Components without
/// any `<slot>` take no children, so their cards render no slot sections.
pub fn parse_astro_slots(source: &str) -> AstroSlots {
    let template = match frontmatter_fence(source).and_then(|caps| caps.get(0)) {
        Some(fence) => &source[fence.end()..],
        None => source,
    };
    let mut slots = AstroSlots::default();
    let name_re = js_re!(r#"\bname\s*=\s*(?:"([^"]*)"|'([^']*)')"#);
    for tag in js_re!(r"<slot\b([^>]*)>").captures_iter(template) {
        let attrs = tag.get(1).map_or("", |m| m.as_str());
        let value = name_re
            .captures(attrs)
            .and_then(|caps| caps.get(1).or_else(|| caps.get(2)))
            .map(|m| m.as_str());
        match value {
            None => slots.has_default = true,
            Some(value) => {
                if !slots.named.iter().any(|name| name == value) {
                    slots.named.push(value.to_string());
                }
            }
        }
    }
    slots
}
