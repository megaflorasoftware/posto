//! MDX-specific parsing for the rich body editor: ESM import statements, JSX
//! component blocks, and the raw constructs we preserve verbatim (exports,
//! block-level expressions, inline JSX). Everything here is plain string
//! scanning, with no real JS parser, tuned for how components are written in
//! markdown content rather than for arbitrary code.
//!
//! The TypeScript indexes strings in UTF-16 units; this port indexes bytes.
//! Every scanner stops only on ASCII delimiters, so each index it returns or
//! slices at is a character boundary, and the results are the same strings.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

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

/// Scans `{…}` starting at `i` (which must be `{`), respecting strings.
/// Returns the index just past the closing brace.
pub(crate) fn scan_braces(src: &str, start: usize) -> Option<usize> {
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
    if pattern == NamePattern::AnyTag && !followed_by_tag_end(src, end) {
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

fn serialize_prop(prop: &MdxProp) -> String {
    match prop.kind {
        MdxPropKind::Spread => format!("{{{}}}", prop.value),
        MdxPropKind::Boolean if prop.value == "true" => prop.name.clone(),
        MdxPropKind::Boolean => format!("{}={{{}}}", prop.name, prop.value),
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

pub fn import_info(statement: &str) -> ImportInfo {
    let collapsed = js_re!(r"\s+").replace_all(statement, " ");
    let re = js_re!(
        r#"^import\s+(?:([A-Za-z_$][\w$]*)\s*,?\s*)?(?:\{([^}]*)\})?\s*(?:from\s+)?['"]([^'"]+)['"]"#
    );
    let Some(caps) = re.captures(&collapsed) else {
        return ImportInfo::default();
    };
    let mut names = Vec::new();
    if let Some(default) = caps.get(1) {
        names.push(default.as_str().to_string());
    }
    if let Some(named) = caps.get(2) {
        let alias_re = js_re!(r"\bas\s+([A-Za-z_$][\w$]*)$");
        for part in named.as_str().split(',') {
            let binding = js_trim(part);
            if binding.is_empty() {
                continue;
            }
            match alias_re.captures(binding).and_then(|c| c.get(1)) {
                Some(alias) => names.push(alias.as_str().to_string()),
                None => names.push(binding.to_string()),
            }
        }
    }
    ImportInfo {
        names,
        spec: caps.get(3).map(|m| m.as_str().to_string()),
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

/// Collects import statements (including multi-line named imports).
pub fn extract_imports(markdown: &str) -> Vec<String> {
    let lines: Vec<&str> = markdown.split('\n').collect();
    let mut statements = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if starts_import(lines[i]) {
            let mut statement = lines[i].to_string();
            while open_braces(&statement) && i + 1 < lines.len() {
                i += 1;
                statement.push('\n');
                statement.push_str(lines[i]);
            }
            statements.push(statement);
        }
        i += 1;
    }
    statements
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
        let mut statement = lines[i].to_string();
        while open_braces(&statement) && i + 1 < lines.len() {
            i += 1;
            statement.push('\n');
            statement.push_str(lines[i]);
        }
        imports.push(statement);
        consumed = i + 1;
        i += 1;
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

/// Resolves `./x` / `../x` against the directory of `file_path`; `None` for
/// bare or aliased specifiers we can't locate.
pub fn resolve_import_path(file_path: &str, spec: &str) -> Option<String> {
    if !spec.starts_with("./") && !spec.starts_with("../") {
        return None;
    }
    let mut segments: Vec<&str> = file_path.split('/').collect();
    segments.pop();
    for part in spec.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                segments.pop();
            }
            _ => segments.push(part),
        }
    }
    Some(segments.join("/"))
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
pub fn component_name_from_file(file_name: &str) -> String {
    let base = js_re!(r"\.[^.]+$").replace(file_name, "");
    let mut name = String::new();
    for part in js_re!(r"[-_. ]+").split(&base) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            // JavaScript uppercases `part[0]`, one UTF-16 unit, which leaves a
            // character outside the BMP as it was.
            if first.len_utf16() == 1 {
                name.extend(first.to_uppercase());
            } else {
                name.push(first);
            }
            name.push_str(chars.as_str());
        }
    }
    name
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstroPropDef {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub optional: bool,
}

/// Prop and slot declarations read from an Astro component's source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AstroComponentSchema {
    pub props: Vec<AstroPropDef>,
    /// A non-object-literal `type Props = …` resolved to canonical Astro type
    /// names. The editor can expand collection `data` aliases using its schemas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub props_type: Option<String>,
    /// Named slots (`<slot name="…">`) declared in the template, in order.
    pub slots: Vec<String>,
    /// Whether the template declares a default (unnamed) `<slot>`.
    pub has_default_slot: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AstroSlots {
    pub named: Vec<String>,
    pub has_default: bool,
}

/// `^---\r?\n[\s\S]*?\r?\n---`, with the script captured.
fn frontmatter_fence(source: &str) -> Option<regex::Captures<'_>> {
    js_re!(r"^---\r?\n([\s\S]*?)\r?\n---").captures(source)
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

/// Parses the members of a TypeScript object-type body (the text between the
/// braces) into prop definitions. Members split on top-level `;`, `,`, or
/// newline; methods are skipped. Used for the `Props` interface and,
/// recursively, for inline object types inside prop declarations.
pub fn parse_type_members(body: &str) -> Vec<AstroPropDef> {
    let member_re = js_re!(r"^\s*(?:readonly\s+)?([A-Za-z_]\w*)(\?)?\s*:\s*([\s\S]+?)[;,]?\s*$");
    let mut defs = Vec::new();
    let flush = |member: &mut String, defs: &mut Vec<AstroPropDef>| {
        if let Some(caps) = member_re.captures(member) {
            if let (Some(name), Some(kind)) = (caps.get(1), caps.get(3)) {
                defs.push(AstroPropDef {
                    name: name.as_str().to_string(),
                    optional: caps.get(2).is_some(),
                    kind: js_trim(kind.as_str()).to_string(),
                });
            }
        }
        member.clear();
    };
    let mut depth = 0i64;
    let mut quote: Option<char> = None;
    let mut member = String::new();
    for ch in body.chars() {
        if let Some(q) = quote {
            member.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '{' | '(' | '<' => depth += 1,
            '}' | ')' | '>' => depth -= 1,
            _ => {}
        }
        if depth == 0 && matches!(ch, ';' | '\n' | ',') {
            flush(&mut member, &mut defs);
        } else {
            member.push(ch);
        }
    }
    flush(&mut member, &mut defs);
    defs
}

const ASTRO_CONTENT_TYPES: &[&str] = &["CollectionEntry", "CollectionKey", "SchemaContext"];

/// A JavaScript `Map<string, string>`: insertion-ordered, and setting an
/// existing key keeps its place. The alias fixed point depends on that order.
#[derive(Default)]
struct OrderedAliases(Vec<(String, String)>);

impl OrderedAliases {
    fn set(&mut self, key: &str, value: String) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key.to_string(), value)),
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Canonical names for `astro:content` type imports, including aliases and a
/// namespace import. This lets the field resolver operate on one spelling.
fn astro_content_type_aliases(script: &str) -> (OrderedAliases, Vec<String>) {
    let mut aliases = OrderedAliases::default();
    let mut namespaces = Vec::new();
    let named = js_re!(r#"import\s+(?:type\s+)?\{([\s\S]*?)\}\s+from\s+["']astro:content["']"#);
    let part_re = js_re!(r"^(\w+)(?:\s+as\s+(\w+))?$");
    let type_prefix = js_re!(r"^type\s+");
    for statement in named.captures_iter(script) {
        let list = statement.get(1).map_or("", |m| m.as_str());
        for raw in list.split(',') {
            let part = type_prefix.replace(js_trim(raw), "");
            let Some(caps) = part_re.captures(&part) else {
                continue;
            };
            let Some(original) = caps.get(1).map(|m| m.as_str()) else {
                continue;
            };
            if !ASTRO_CONTENT_TYPES.contains(&original) {
                continue;
            }
            let local = caps.get(2).map_or(original, |m| m.as_str());
            aliases.set(local, original.to_string());
        }
    }
    let namespace =
        js_re!(r#"import\s+(?:type\s+)?\*\s+as\s+(\w+)\s+from\s+["']astro:content["']"#);
    for statement in namespace.captures_iter(script) {
        if let Some(name) = statement.get(1) {
            namespaces.push(name.as_str().to_string());
        }
    }
    (aliases, namespaces)
}

/// `source.replace(new RegExp(`\\b${from}\\b`, "g"), to)`. The replacement is
/// literal: JavaScript would expand `$` patterns in `to`, but type text with
/// `$&` or `$1` in it does not occur in Astro props.
fn replace_type_name(source: &str, from: &str, to: &str) -> String {
    let pattern = format!(r"(?-u:\b){}(?-u:\b)", regex::escape(from));
    match Regex::new(&pattern) {
        Ok(re) => re.replace_all(source, regex::NoExpand(to)).into_owned(),
        Err(_) => source.to_string(),
    }
}

fn canonical_astro_content_type(
    kind: &str,
    aliases: &OrderedAliases,
    namespaces: &[String],
) -> String {
    let inline = js_re!(
        r#"import\s*\(\s*["']astro:content["']\s*\)\s*\.\s*(CollectionEntry|CollectionKey|SchemaContext)"#
    );
    let mut resolved = inline.replace_all(kind, "$1").into_owned();
    for namespace in namespaces {
        let pattern = format!(
            r"\b{}\s*\.\s*(CollectionEntry|CollectionKey|SchemaContext)\b",
            regex::escape(namespace)
        );
        if let Ok(re) = Regex::new(&js_pattern(&pattern)) {
            resolved = re.replace_all(&resolved, "$1").into_owned();
        }
    }
    // Local aliases may point at an imported alias, so repeat to a fixed point.
    for _ in 0..aliases.0.len() + 1 {
        let before = resolved.clone();
        for (from, to) in &aliases.0 {
            resolved = replace_type_name(&resolved, from, to);
        }
        if resolved == before {
            break;
        }
    }
    resolved
}

/// Non-generic local aliases such as
/// `type PostData = CollectionEntry<'posts'>['data']`.
fn local_type_aliases(script: &str, aliases: &mut OrderedAliases, namespaces: &[String]) {
    let declaration = js_re!(r"(?:export\s+)?type\s+(\w+)\s*=\s*");
    let bytes = script.as_bytes();
    let mut last_index = 0;
    while last_index <= script.len() {
        let Some(caps) = declaration.captures_at(script, last_index) else {
            break;
        };
        let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) else {
            break;
        };
        last_index = whole.end();
        let mut depth = 0i64;
        let mut quote: Option<u8> = None;
        let mut end = whole.end();
        while end < bytes.len() {
            let ch = bytes[end];
            if let Some(q) = quote {
                if ch == b'\\' {
                    end += 1;
                } else if ch == q {
                    quote = None;
                }
            } else if matches!(ch, b'"' | b'\'' | b'`') {
                quote = Some(ch);
            } else if matches!(ch, b'<' | b'(' | b'[' | b'{') {
                depth += 1;
            } else if matches!(ch, b'>' | b')' | b']' | b'}') {
                depth -= 1;
            } else if ch == b';' && depth == 0 {
                break;
            }
            end += 1;
        }
        if end >= bytes.len() {
            continue;
        }
        let value = js_trim(&script[whole.end()..end]);
        if !value.is_empty() {
            let canonical = canonical_astro_content_type(value, aliases, namespaces);
            aliases.set(name.as_str(), canonical);
        }
        last_index = end + 1;
    }
}

/// The frontmatter script of an Astro component, or the whole source.
fn astro_script(source: &str) -> &str {
    match frontmatter_fence(source).and_then(|caps| caps.get(1)) {
        Some(script) => script.as_str(),
        None => source,
    }
}

fn collect_aliases(
    script: &str,
    imported_types: &[(String, String)],
) -> (OrderedAliases, Vec<String>) {
    let (mut aliases, namespaces) = astro_content_type_aliases(script);
    for (name, kind) in imported_types {
        aliases.set(name, kind.clone());
    }
    local_type_aliases(script, &mut aliases, &namespaces);
    (aliases, namespaces)
}

/// Extracts the `Props` interface (or `type Props = {…}`) from an Astro
/// component's frontmatter script. Only top-level members are read as
/// definitions; inline object types stay in the member's type text.
/// `imported_types` maps imported type names to their resolved text.
pub fn parse_astro_props(source: &str, imported_types: &[(String, String)]) -> Vec<AstroPropDef> {
    let script = astro_script(source);
    let (aliases, namespaces) = collect_aliases(script, imported_types);
    let head = js_re!(
        r"(?:export\s+)?(?:interface\s+Props(?:\s+extends\s+[^{]+)?\s*|type\s+Props\s*=\s*)\{"
    );
    let Some(head) = head.find(script) else {
        return Vec::new();
    };
    let body_start = head.end();
    let Some(end) = scan_braces(script, head.end() - 1) else {
        return Vec::new();
    };
    parse_type_members(&script[body_start..end - 1])
        .into_iter()
        .map(|def| AstroPropDef {
            kind: canonical_astro_content_type(&def.kind, &aliases, &namespaces),
            ..def
        })
        .collect()
}

/// Returns a non-object-literal `type Props = …` expression. This covers the
/// common `type Props = CollectionEntry<'posts'>['data']` shape, whose members
/// can only be expanded once generated collection schemas are available.
pub fn parse_astro_props_type(source: &str, imported_types: &[(String, String)]) -> Option<String> {
    let script = astro_script(source);
    let (aliases, namespaces) = collect_aliases(script, imported_types);
    let alias = aliases.get("Props")?;
    if js_trim(alias).starts_with('{') {
        return None;
    }
    Some(canonical_astro_content_type(alias, &aliases, &namespaces))
}

/// Resolves one exported interface/type from an Astro frontmatter script.
/// Used by component schema loading to follow relative `import type` aliases.
pub fn parse_astro_exported_type(source: &str, name: &str) -> Option<String> {
    let script = astro_script(source);
    let (aliases, namespaces) = collect_aliases(script, &[]);

    let escaped = regex::escape(name);
    let interface_head = Regex::new(&js_pattern(&format!(
        r"export\s+interface\s+{escaped}(?:\s+extends\s+[^\{{]+)?\s*\{{"
    )))
    .ok()
    .and_then(|re| re.find(script).map(|m| (m.start(), m.as_str().rfind('{'))));
    if let Some((start, Some(brace))) = interface_head {
        let open = start + brace;
        if let Some(end) = scan_braces(script, open) {
            return Some(canonical_astro_content_type(
                &script[open..end],
                &aliases,
                &namespaces,
            ));
        }
    }

    let exported_type = Regex::new(&js_pattern(&format!(r"export\s+type\s+{escaped}\s*=")))
        .is_ok_and(|re| re.is_match(script));
    if !exported_type {
        return None;
    }
    aliases
        .get(name)
        .map(|alias| canonical_astro_content_type(alias, &aliases, &namespaces))
}
