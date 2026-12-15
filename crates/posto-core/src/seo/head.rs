//! Search and social metadata from a rendered page's HTML, read without a DOM.
//! Ported from `packages/core/src/seo/head.ts`, which answers the way
//! DOMParser + querySelector do for the tags the previews read: the first
//! matching element in document order wins, comments and the contents of
//! scripts, styles and templates are not markup, and the values are the
//! decoded attribute and title text.
//!
//! The scanners only stop at ASCII delimiters, so byte offsets always land on
//! character boundaries and slicing the `&str` with them is safe. The
//! TypeScript counts UTF-16 code units instead; for the same reason the two
//! agree on every boundary.

use serde::{Deserialize, Serialize};

use super::entities_table::HTML_DECODE_TREE;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeoData {
    pub title: Option<String>,
    pub description: Option<String>,
    pub og_title: Option<String>,
    pub og_description: Option<String>,
    pub og_image: Option<String>,
    pub og_url: Option<String>,
    pub og_site_name: Option<String>,
    pub twitter_card: Option<String>,
    pub twitter_title: Option<String>,
    pub twitter_description: Option<String>,
    pub twitter_image: Option<String>,
    pub canonical: Option<String>,
    pub favicon: Option<String>,
}

/// Attributes in source order. A repeated attribute is dropped when parsed,
/// so names are unique.
type Attributes = Vec<(String, String)>;

fn attribute<'a>(attributes: &'a Attributes, name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

struct Element {
    name: String,
    attributes: Attributes,
    /// Decoded text, for `<title>` (the only element whose text is read).
    text: Option<String>,
}

/// Elements whose contents are text up to their end tag, not markup.
/// `title` and `textarea` decode character references; the rest don't.
const RAW_TEXT: [&str; 9] = [
    "script", "style", "title", "textarea", "xmp", "iframe", "noembed", "noframes", "template",
];

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\t' | b'\r' | 0x0c)
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

fn find_byte(haystack: &[u8], needle: u8, from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .iter()
        .position(|&byte| byte == needle)
        .map(|at| at + from)
}

/// Every start tag in document order, with its attributes.
struct Elements<'a> {
    html: &'a str,
    /// `html` with ASCII letters lowercased, for finding raw-text end tags
    /// case-insensitively. The TypeScript lowercases all of Unicode, which can
    /// change the length (`İ` becomes two code units) and shift its indices;
    /// lowercasing only ASCII keeps every offset in place.
    lower: Vec<u8>,
    index: usize,
}

impl<'a> Elements<'a> {
    fn new(html: &'a str) -> Self {
        Elements {
            html,
            lower: html.as_bytes().to_ascii_lowercase(),
            index: 0,
        }
    }
}

impl Iterator for Elements<'_> {
    type Item = Element;

    fn next(&mut self) -> Option<Element> {
        let html = self.html;
        let bytes = html.as_bytes();
        let length = bytes.len();
        while self.index < length {
            let open = find_byte(bytes, b'<', self.index)?;
            if bytes[open..].starts_with(b"<!--") {
                self.index = comment_end(bytes, open + 4);
                continue;
            }
            let next = bytes.get(open + 1).copied();
            if matches!(next, Some(b'!' | b'?' | b'/')) {
                // Doctype, bogus comment or end tag.
                self.index = find_byte(bytes, b'>', open + 2).map_or(length, |close| close + 1);
                continue;
            }
            if !next.is_some_and(|byte| byte.is_ascii_alphabetic()) {
                self.index = open + 1;
                continue;
            }
            // Tag name.
            let mut cursor = open + 1;
            while cursor < length
                && !is_space(bytes[cursor])
                && bytes[cursor] != b'/'
                && bytes[cursor] != b'>'
            {
                cursor += 1;
            }
            // Full Unicode lowercasing, as JavaScript's `toLowerCase`, so a
            // name spelled with the Kelvin sign still reads as `link`.
            let name = html[open + 1..cursor].to_lowercase();
            // Attributes, up to the `>` that isn't inside a quoted value.
            let mut attributes = Attributes::new();
            while cursor < length && bytes[cursor] != b'>' {
                let byte = bytes[cursor];
                if is_space(byte) || byte == b'/' {
                    cursor += 1;
                    continue;
                }
                let name_start = cursor;
                cursor += 1;
                while cursor < length
                    && !is_space(bytes[cursor])
                    && bytes[cursor] != b'/'
                    && bytes[cursor] != b'>'
                    && bytes[cursor] != b'='
                {
                    cursor += 1;
                }
                let attribute_name = html[name_start..cursor].to_lowercase();
                let mut value = "";
                let mut lookahead = cursor;
                while lookahead < length && is_space(bytes[lookahead]) {
                    lookahead += 1;
                }
                if bytes.get(lookahead) == Some(&b'=') {
                    cursor = lookahead + 1;
                    while cursor < length && is_space(bytes[cursor]) {
                        cursor += 1;
                    }
                    match bytes.get(cursor).copied() {
                        Some(quote @ (b'"' | b'\'')) => {
                            let end = find_byte(bytes, quote, cursor + 1);
                            value = &html[cursor + 1..end.unwrap_or(length)];
                            cursor = end.map_or(length, |end| end + 1);
                        }
                        _ => {
                            let value_start = cursor;
                            while cursor < length
                                && !is_space(bytes[cursor])
                                && bytes[cursor] != b'>'
                            {
                                cursor += 1;
                            }
                            value = &html[value_start..cursor];
                        }
                    }
                }
                // A repeated attribute is dropped; the first one counts.
                if attribute(&attributes, &attribute_name).is_none() {
                    attributes.push((attribute_name, decode_html_attribute(value)));
                }
            }
            let tag_end = (cursor + 1).min(length);
            if RAW_TEXT.contains(&name.as_str()) {
                let (start, end) = find_end_tag(bytes, &self.lower, &name, tag_end);
                let text = (name == "title").then(|| decode_html(&html[tag_end..start]));
                self.index = end;
                return Some(Element {
                    name,
                    attributes,
                    text,
                });
            }
            self.index = tag_end;
            return Some(Element {
                name,
                attributes,
                text: None,
            });
        }
        None
    }
}

/// Where the comment whose text starts at `from` ends: after `-->` or
/// `--!>`, or right away for the empty `<!-->` and `<!--->`, as HTML parses
/// them.
fn comment_end(html: &[u8], from: usize) -> usize {
    let rest = html.get(from..).unwrap_or_default();
    if rest.starts_with(b">") {
        return from + 1;
    }
    if rest.starts_with(b"->") {
        return from + 2;
    }
    let close = [find(html, b"-->", from), find(html, b"--!>", from)]
        .into_iter()
        .flatten()
        .min();
    match close {
        None => html.len(),
        Some(close) if html[close..].starts_with(b"-->") => close + 3,
        Some(close) => close + 4,
    }
}

/// Where a raw-text element's end tag starts and ends (case-insensitive;
/// `lower` is `html` with ASCII lowercased).
fn find_end_tag(html: &[u8], lower: &[u8], name: &str, from: usize) -> (usize, usize) {
    let needle = format!("</{name}");
    let mut search = from;
    loop {
        let Some(start) = find(lower, needle.as_bytes(), search) else {
            return (html.len(), html.len());
        };
        let after = html.get(start + needle.len()).copied();
        if after.is_none_or(|byte| byte == b'>' || byte == b'/' || is_space(byte)) {
            let end = find_byte(html, b'>', start).map_or(html.len(), |close| close + 1);
            return (start, end);
        }
        search = start + 2;
    }
}

/// Decodes character references the way HTML does in text (for example a
/// title): every named reference, numeric ones, and the legacy names that
/// work without a semicolon.
pub fn decode_entities(text: &str) -> String {
    if text.contains('&') {
        decode_html(text)
    } else {
        text.to_string()
    }
}

/// `rel` values compare ASCII case-insensitively in HTML, as in selectors.
fn rel_is(attributes: &Attributes, value: &str) -> bool {
    attribute(attributes, "rel").is_some_and(|rel| rel.to_lowercase() == value)
}

/// JavaScript's `x || null` for an optional string: empty is absent.
fn non_empty(value: Option<&str>) -> Option<String> {
    value.filter(|value| !value.is_empty()).map(str::to_string)
}

/// The search and social metadata in a page's HTML.
pub fn parse_seo_head(html: &str) -> SeoData {
    // The outer `Option` is "seen yet"; the first element decides, even when
    // its value is empty.
    let mut title: Option<Option<String>> = None;
    let mut metas: Vec<Attributes> = Vec::new();
    let mut canonical: Option<Option<String>> = None;
    let mut favicon: Option<Option<String>> = None;
    for element in Elements::new(html) {
        match element.name.as_str() {
            "title" => {
                if title.is_none() {
                    title = Some(non_empty(element.text.as_deref().map(js_trim)));
                }
            }
            "meta" => metas.push(element.attributes),
            "link" => {
                let attributes = &element.attributes;
                if canonical.is_none() && rel_is(attributes, "canonical") {
                    canonical = Some(non_empty(attribute(attributes, "href")));
                }
                if favicon.is_none()
                    && (rel_is(attributes, "icon") || rel_is(attributes, "shortcut icon"))
                {
                    favicon = Some(non_empty(attribute(attributes, "href")));
                }
            }
            _ => {}
        }
    }
    let meta = |key: &str, value: &str| -> Option<String> {
        let found = metas
            .iter()
            .find(|attributes| attribute(attributes, key) == Some(value))?;
        non_empty(attribute(found, "content").map(js_trim))
    };
    SeoData {
        title: title.flatten(),
        description: meta("name", "description"),
        og_title: meta("property", "og:title"),
        og_description: meta("property", "og:description"),
        og_image: meta("property", "og:image"),
        og_url: meta("property", "og:url"),
        og_site_name: meta("property", "og:site_name"),
        twitter_card: meta("name", "twitter:card"),
        twitter_title: meta("name", "twitter:title"),
        twitter_description: meta("name", "twitter:description"),
        twitter_image: meta("name", "twitter:image"),
        canonical: canonical.flatten(),
        favicon: favicon.flatten(),
    }
}

/// Shortens text the way the search and social cards clip it.
///
/// Lengths are UTF-16 code units, as in JavaScript. Where the cut would fall
/// between the two halves of a surrogate pair, the whole character is
/// dropped; JavaScript would keep a lone high surrogate there.
pub fn truncate_seo_text(text: &str, max: usize) -> String {
    let length = text.encode_utf16().count();
    if length <= max {
        return text.to_string();
    }
    // `slice(0, max - 1)` with `max` 0 is `slice(0, -1)`: all but the last unit.
    let limit = max.checked_sub(1).unwrap_or(length - 1);
    let mut units = 0;
    let mut end = 0;
    for (at, character) in text.char_indices() {
        units += character.len_utf16();
        if units > limit {
            break;
        }
        end = at + character.len_utf8();
    }
    format!("{}…", js_trim_end(&text[..end]))
}

/// JavaScript's whitespace for `trim`: WhiteSpace and LineTerminator. Unlike
/// `char::is_whitespace` it includes U+FEFF and leaves out U+0085.
fn is_js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_js_whitespace)
}

// Character reference decoding, ported from the npm `entities` package 6.0.1
// (`src/decode.ts`) so that titles and attributes decode exactly as they do
// in the TypeScript. It walks the package's own trie, copied into
// `entities_table.rs`. Entity names are ASCII, so stepping through bytes
// rather than UTF-16 code units matches every name and counts the same.

const VALUE_LENGTH: u16 = 0b1100_0000_0000_0000;
const BRANCH_LENGTH: u16 = 0b0011_1111_1000_0000;
const JUMP_TABLE: u16 = 0b0000_0000_0111_1111;

/// Numeric results stop growing here. Anything above U+10FFFF becomes
/// U+FFFD, so the exact size of a longer number doesn't matter.
const NUMERIC_CEILING: u32 = 0x11_0000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DecodingMode {
    /// Text, where references can end with any character.
    Legacy,
    /// Attribute values, where a legacy reference followed by `=` or an
    /// alphanumeric stays as written.
    Attribute,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DecoderState {
    EntityStart,
    NumericStart,
    NumericDecimal,
    NumericHex,
    NamedEntity,
}

/// Decodes an HTML string as text: `decodeHTML` from `entities`.
pub fn decode_html(text: &str) -> String {
    decode_with_trie(text, DecodingMode::Legacy)
}

/// Decodes an HTML attribute value: `decodeHTMLAttribute` from `entities`.
pub fn decode_html_attribute(text: &str) -> String {
    decode_with_trie(text, DecodingMode::Attribute)
}

fn decode_with_trie(input: &str, mode: DecodingMode) -> String {
    let bytes = input.as_bytes();
    let mut output = String::with_capacity(input.len());
    let mut last_index = 0;
    let mut offset = 0;
    while let Some(found) = find_byte(bytes, b'&', offset) {
        offset = found;
        output.push_str(&input[last_index..offset]);
        let mut decoder = EntityDecoder::new(mode);
        // Skip the `&`.
        match decoder.write(bytes, offset + 1, &mut output) {
            None => {
                last_index = offset + decoder.end(&mut output);
                break;
            }
            Some(length) => {
                last_index = offset + length;
                // A length of 0 means no reference here: skip the `&`.
                offset = if length == 0 {
                    last_index + 1
                } else {
                    last_index
                };
            }
        }
    }
    output.push_str(&input[last_index..]);
    output
}

fn tree_at(index: usize) -> u16 {
    HTML_DECODE_TREE.get(index).copied().unwrap_or(0)
}

/// One reference being decoded. `write` returns how many bytes of input the
/// reference used (counting the `&`), 0 when there is none, or `None` when
/// the input ended inside it and `end` must settle it.
struct EntityDecoder {
    mode: DecodingMode,
    state: DecoderState,
    consumed: usize,
    /// The numeric value read so far, capped at [`NUMERIC_CEILING`].
    numeric: u32,
    /// The trie index of the longest legacy name matched so far; 0 is none.
    legacy: usize,
    tree_index: usize,
    excess: usize,
}

impl EntityDecoder {
    fn new(mode: DecodingMode) -> Self {
        EntityDecoder {
            mode,
            state: DecoderState::EntityStart,
            consumed: 1,
            numeric: 0,
            legacy: 0,
            tree_index: 0,
            excess: 1,
        }
    }

    fn write(&mut self, input: &[u8], offset: usize, output: &mut String) -> Option<usize> {
        if input.get(offset) == Some(&b'#') {
            self.state = DecoderState::NumericStart;
            self.consumed += 1;
            return self.numeric_start(input, offset + 1, output);
        }
        self.state = DecoderState::NamedEntity;
        self.named_entity(input, offset, output)
    }

    fn numeric_start(&mut self, input: &[u8], offset: usize, output: &mut String) -> Option<usize> {
        let byte = *input.get(offset)?;
        if byte | 0x20 == b'x' {
            self.state = DecoderState::NumericHex;
            self.consumed += 1;
            return self.numeric_digits(input, offset + 1, 16, output);
        }
        self.state = DecoderState::NumericDecimal;
        self.numeric_digits(input, offset, 10, output)
    }

    fn numeric_digits(
        &mut self,
        input: &[u8],
        offset: usize,
        base: u32,
        output: &mut String,
    ) -> Option<usize> {
        // Digits before the first, so a reference without any is rejected.
        let expected_length = if base == 16 { 3 } else { 2 };
        for &byte in &input[offset.min(input.len())..] {
            let Some(digit) = (byte as char).to_digit(base) else {
                return Some(self.emit_numeric(byte, expected_length, output));
            };
            self.numeric = (self.numeric * base + digit).min(NUMERIC_CEILING);
            self.consumed += 1;
        }
        None
    }

    fn emit_numeric(&mut self, last: u8, expected_length: usize, output: &mut String) -> usize {
        if self.consumed <= expected_length {
            return 0;
        }
        if last == b';' {
            self.consumed += 1;
        }
        output.push(replace_code_point(self.numeric));
        self.consumed
    }

    fn named_entity(
        &mut self,
        input: &[u8],
        mut offset: usize,
        output: &mut String,
    ) -> Option<usize> {
        let mut current = tree_at(self.tree_index);
        let mut value_length = (current & VALUE_LENGTH) >> 14;
        while offset < input.len() {
            let byte = input[offset];
            let child = determine_branch(
                current,
                self.tree_index + usize::from(value_length.max(1)),
                byte,
            );
            let Some(child) = child else {
                let keep = self.legacy == 0
                    || (self.mode == DecodingMode::Attribute
                        && (value_length == 0 || is_entity_in_attribute_invalid_end(byte)));
                return Some(if keep {
                    0
                } else {
                    self.emit_not_terminated(output)
                });
            };
            self.tree_index = child;
            current = tree_at(child);
            value_length = (current & VALUE_LENGTH) >> 14;
            if value_length != 0 {
                if byte == b';' {
                    let consumed = self.consumed + self.excess;
                    return Some(emit_named_data(child, value_length, consumed, output));
                }
                self.legacy = child;
                self.consumed += self.excess;
                self.excess = 0;
            }
            offset += 1;
            self.excess += 1;
        }
        None
    }

    fn emit_not_terminated(&self, output: &mut String) -> usize {
        let value_length = (tree_at(self.legacy) & VALUE_LENGTH) >> 14;
        emit_named_data(self.legacy, value_length, self.consumed, output)
    }

    /// Settles a reference the input ended inside.
    fn end(&mut self, output: &mut String) -> usize {
        match self.state {
            DecoderState::NamedEntity => {
                // In an attribute, only a legacy name that ends the input
                // exactly counts; `&notin` at the end stays as written.
                if self.legacy != 0
                    && (self.mode != DecodingMode::Attribute || self.legacy == self.tree_index)
                {
                    self.emit_not_terminated(output)
                } else {
                    0
                }
            }
            DecoderState::NumericDecimal => self.emit_numeric(0, 2, output),
            DecoderState::NumericHex => self.emit_numeric(0, 3, output),
            DecoderState::NumericStart | DecoderState::EntityStart => 0,
        }
    }
}

fn is_entity_in_attribute_invalid_end(byte: u8) -> bool {
    byte == b'=' || byte.is_ascii_alphanumeric()
}

/// Writes the value stored at trie node `result`: one or two UTF-16 code
/// units (two for characters outside the BMP and for two-character
/// references).
fn emit_named_data(
    result: usize,
    value_length: u16,
    consumed: usize,
    output: &mut String,
) -> usize {
    let units = match value_length {
        1 => [tree_at(result) & !VALUE_LENGTH, 0],
        3 => [tree_at(result + 1), tree_at(result + 2)],
        _ => [tree_at(result + 1), 0],
    };
    let count = if value_length == 3 { 2 } else { 1 };
    output.extend(
        char::decode_utf16(units[..count].iter().copied())
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)),
    );
    consumed
}

/// The trie child of `current` for `byte`, whose branches start at
/// `node_index`.
fn determine_branch(current: u16, node_index: usize, byte: u8) -> Option<usize> {
    let branch_count = usize::from((current & BRANCH_LENGTH) >> 7);
    let jump_offset = current & JUMP_TABLE;
    let byte = u16::from(byte);

    // A single branch, stored in the jump offset.
    if branch_count == 0 {
        return (jump_offset != 0 && byte == jump_offset).then_some(node_index);
    }

    // A jump table of child indices plus one (0 is no branch).
    if jump_offset != 0 {
        let value = usize::from(byte.checked_sub(jump_offset)?);
        if value >= branch_count {
            return None;
        }
        return usize::from(tree_at(node_index + value)).checked_sub(1);
    }

    // A sorted dictionary of branch characters, then their child indices.
    let keys = HTML_DECODE_TREE.get(node_index..node_index + branch_count)?;
    let position = keys.binary_search(&byte).ok()?;
    Some(usize::from(tree_at(node_index + branch_count + position)))
}

/// The character a numeric reference stands for: the HTML spec's
/// replacements for C1 controls, and U+FFFD for 0, surrogates and anything
/// past U+10FFFF.
fn replace_code_point(code_point: u32) -> char {
    let replaced = match code_point {
        0 => 0xfffd,
        0xd800..=0xdfff => 0xfffd,
        0x11_0000.. => 0xfffd,
        128 => 8364,
        130 => 8218,
        131 => 402,
        132 => 8222,
        133 => 8230,
        134 => 8224,
        135 => 8225,
        136 => 710,
        137 => 8240,
        138 => 352,
        139 => 8249,
        140 => 338,
        142 => 381,
        145 => 8216,
        146 => 8217,
        147 => 8220,
        148 => 8221,
        149 => 8226,
        150 => 8211,
        151 => 8212,
        152 => 732,
        153 => 8482,
        154 => 353,
        155 => 8250,
        156 => 339,
        158 => 382,
        159 => 376,
        other => other,
    };
    char::from_u32(replaced).unwrap_or(char::REPLACEMENT_CHARACTER)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <!-- <title>Commented out</title> <meta name="description" content="no"> -->
  <title>
    Hello &amp; welcome &#8212; Posto&#39;s blog
  </title>
  <meta name="description" content="  A post about &quot;things&quot;.  ">
  <meta property="og:title" content='Open &amp; Graph'>
  <meta property="og:description" content="OG description">
  <meta property="og:image" content="/images/cover.png?w=1200&h=630">
  <meta property="og:url" content=https://example.com/blog/hello/>
  <meta property="og:site_name" content="Example">
  <meta name="twitter:card" content="summary">
  <meta name="twitter:image" content="https://cdn.example.com/x.jpg">
  <link rel="Canonical" href="https://example.com/blog/hello/">
  <link rel="icon" type="image/svg+xml" href="/favicon.svg">
  <link rel="shortcut icon" href="/favicon.ico">
  <script>document.write('<meta name="twitter:title" content="from script">')</script>
  <style>/* <meta property="og:title" content="from style"> */</style>
</head>
<body><svg><title>Logo</title></svg></body>
</html>"#;

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    #[test]
    fn reads_the_head_the_way_domparser_does() {
        assert_eq!(
            parse_seo_head(PAGE),
            SeoData {
                title: some("Hello & welcome — Posto's blog"),
                description: some("A post about \"things\"."),
                og_title: some("Open & Graph"),
                og_description: some("OG description"),
                og_image: some("/images/cover.png?w=1200&h=630"),
                og_url: some("https://example.com/blog/hello/"),
                og_site_name: some("Example"),
                twitter_card: some("summary"),
                twitter_title: None,
                twitter_description: None,
                twitter_image: some("https://cdn.example.com/x.jpg"),
                canonical: some("https://example.com/blog/hello/"),
                favicon: some("/favicon.svg"),
            }
        );
    }

    #[test]
    fn takes_the_first_matching_element_even_when_it_is_empty() {
        let seo = parse_seo_head(
            r#"<title></title><title>Second</title>
       <meta name="description" content="">
       <meta name="description" content="Second">
       <meta property="og:title">"#,
        );
        assert_eq!(seo.title, None);
        assert_eq!(seo.description, None);
        assert_eq!(seo.og_title, None);
    }

    #[test]
    fn matches_names_and_properties_exactly_but_rel_case_insensitively() {
        let seo = parse_seo_head(
            r#"<META NAME="Description" CONTENT="wrong case"><meta name="description" content="right">
       <LINK REL="SHORTCUT ICON" HREF="/icon.png">"#,
        );
        assert_eq!(seo.description, some("right"));
        assert_eq!(seo.favicon, some("/icon.png"));
    }

    #[test]
    fn handles_quotes_gt_in_values_and_unterminated_markup() {
        assert_eq!(
            parse_seo_head(r#"<meta name="description" content="a > b">"#).description,
            some("a > b")
        );
        assert_eq!(
            parse_seo_head("<meta name=description content=plain>").description,
            some("plain")
        );
        assert_eq!(parse_seo_head("<title>Unclosed").title, some("Unclosed"));
        assert_eq!(
            parse_seo_head("<!-- never closed <title>x</title>").title,
            None
        );
        let empty = parse_seo_head("");
        assert_eq!(empty.title, None);
        assert_eq!(empty.favicon, None);
        assert_eq!(empty.canonical, None);
    }

    #[test]
    fn ignores_metadata_inside_templates() {
        let seo = parse_seo_head(
            r#"<template><meta name="description" content="templated"></template><meta name="description" content="real">"#,
        );
        assert_eq!(seo.description, some("real"));
    }

    #[test]
    fn parses_empty_and_bang_closed_comments_as_html_does() {
        let seo = parse_seo_head(
            r#"<!--><title>A</title><meta name="description" content="d"><!-- x -->"#,
        );
        assert_eq!(seo.title, some("A"));
        assert_eq!(seo.description, some("d"));
        assert_eq!(parse_seo_head("<!---><title>B</title>").title, some("B"));
        assert_eq!(
            parse_seo_head("<!-- a --!><title>C</title>").title,
            some("C")
        );
    }

    #[test]
    fn decodes_attributes_without_breaking_query_strings() {
        let seo = parse_seo_head(
            r#"<title>&frac12; price&excl;</title><link rel="canonical" href="/?a=1&copy=2&amp;b=&frac12;">"#,
        );
        assert_eq!(seo.title, some("½ price!"));
        assert_eq!(seo.canonical, some("/?a=1&copy=2&b=½"));
    }

    #[test]
    fn skips_many_scripts_and_styles() {
        let filler = "<script>let a = '<title>no</title>';</script><STYLE>p{}</STYLE>".repeat(2000);
        let seo = parse_seo_head(&format!("<head>{filler}<title>After</title></head>"));
        assert_eq!(seo.title, some("After"));
    }

    #[test]
    fn keeps_the_first_of_repeated_attributes() {
        assert_eq!(
            parse_seo_head(r#"<meta name="description" content="one" content="two">"#).description,
            some("one")
        );
    }

    #[test]
    fn decodes_numeric_named_and_legacy_references() {
        assert_eq!(
            decode_entities("&#x27;&#39;&#150;&eacute;&nbsp;&amp"),
            "''–é\u{a0}&"
        );
        assert_eq!(decode_entities("&frac12;&Scaron;&oelig; &eacute"), "½Šœ é");
        // In text, unlike attributes, legacy names decode before `=` and letters.
        assert_eq!(
            decode_entities("&unknown; &copy=1 &ampx"),
            "&unknown; ©=1 &x"
        );
        assert_eq!(decode_entities("&#0;&#x110000;"), "\u{fffd}\u{fffd}");
    }

    #[test]
    fn clips_with_an_ellipsis() {
        assert_eq!(truncate_seo_text("short", 10), "short");
        assert_eq!(truncate_seo_text("a long title here", 8), "a long…");
    }

    #[test]
    fn truncation_counts_utf16_units_and_never_splits_a_character() {
        // "😀" is two UTF-16 units, so "ab😀cd" is 6 long.
        assert_eq!(truncate_seo_text("ab😀cd", 6), "ab😀cd");
        assert_eq!(truncate_seo_text("ab😀cd", 5), "ab😀…");
        // The cut after one unit of the pair drops the whole character.
        assert_eq!(truncate_seo_text("ab😀cd", 4), "ab…");
        assert_eq!(truncate_seo_text("abc", 0), "ab…");
    }

    #[test]
    fn trims_javascript_whitespace() {
        let seo = parse_seo_head("<title>\u{feff} Title \u{3000}</title>");
        assert_eq!(seo.title, some("Title"));
        // U+0085 isn't whitespace to JavaScript.
        let seo = parse_seo_head("<title>\u{85}Title</title>");
        assert_eq!(seo.title, some("\u{85}Title"));
    }

    #[test]
    fn keeps_non_ascii_text_intact() {
        let seo = parse_seo_head(
            r#"<titlé x><title>日本語 &amp; café</title><meta name="description" content="naïve &eacute; 😀">"#,
        );
        assert_eq!(seo.title, some("日本語 & café"));
        assert_eq!(seo.description, some("naïve é 😀"));
    }
}
