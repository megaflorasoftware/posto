//! The custom `marked` tokenizers TipTap registers: the ordered-list one from
//! `@tiptap/extension-list`, and the desktop editor's own ones from
//! `EditableImage.tsx`, `HtmlNodes.tsx` and `MdxNodes.tsx`.

use super::js::{is_js_space, js_re, js_trim, js_trim_start, slice_utf16_from, utf16_len};
use super::marked::{Level, Lexer, Token, TokenizerExtension};
use posto_core::mdx::{
    dedent, is_block_html_tag, scan_html_element, scan_jsx_block, split_slots, JsxBlock,
    SlotPieceKind,
};
use std::sync::Arc;

/// The extensions in TipTap's registration order (sorted extension list),
/// which is the order `marked.use()` sees them.
pub(crate) fn registered(mdx: bool) -> Vec<Arc<dyn TokenizerExtension>> {
    let mut list: Vec<Arc<dyn TokenizerExtension>> = vec![
        Arc::new(OrderedList),
        Arc::new(BlockImage),
        Arc::new(HtmlBlock),
        Arc::new(HtmlInline),
    ];
    if mdx {
        list.push(Arc::new(MdxImport));
        list.push(Arc::new(MdxComponent));
        list.push(Arc::new(MdxRawBlock));
        list.push(Arc::new(MdxRawInline));
    }
    list
}

/// What TipTap's tokenizer wrapper returns: the token plus `tokens: []`.
fn custom_token(kind: &str, raw: &str) -> Token {
    Token {
        kind: kind.to_string(),
        raw: raw.to_string(),
        tokens: Some(Vec::new()),
        ..Token::default()
    }
}

/// `/(^|\n)PATTERN/.exec(src)` start: the index just past the newline.
fn line_start(src: &str, matches_at: impl Fn(&str) -> bool) -> Option<usize> {
    if matches_at(src) {
        return Some(0);
    }
    src.match_indices('\n')
        .map(|(at, _)| at + 1)
        .find(|&at| matches_at(&src[at..]))
}

fn starts_tag(rest: &str, first: impl Fn(u8) -> bool) -> bool {
    let bytes = rest.as_bytes();
    bytes.first() == Some(&b'<') && bytes.get(1).is_some_and(|&b| first(b))
}

fn html_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b':'
}

/// `src.search(/<[...]/)`.
fn search_tag(src: &str, first: impl Fn(u8) -> bool) -> Option<usize> {
    src.as_bytes()
        .windows(2)
        .position(|pair| pair[0] == b'<' && first(pair[1]))
}

pub(crate) struct BlockImage;

impl TokenizerExtension for BlockImage {
    fn name(&self) -> &str {
        "blockImage"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        line_start(src, |rest| rest.starts_with("!["))
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let re = js_re!(
            r#"^!\[([^\]]*)\]\((\S+?)(?:\s+(?:"([^"]*)"|'([^']*)'|\(([^)]*)\)))?\)[ \t]*(?:\n|$)"#
        );
        let caps = re.captures(src)?;
        let group = |i: usize| caps.get(i).map(|m| m.as_str().to_string());
        // Differs from the TypeScript on purpose: two images with nothing
        // between them matched there as one, with a path running through both.
        if caps.get(2)?.as_str().contains("![") {
            return None;
        }
        let mut token = custom_token("blockImage", caps.get(0)?.as_str());
        token.text = group(1);
        token.href = group(2);
        token.title = group(3).or_else(|| group(4)).or_else(|| group(5));
        Some(token)
    }
}

pub(crate) struct HtmlInline;

impl TokenizerExtension for HtmlInline {
    fn name(&self) -> &str {
        "htmlInline"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        search_tag(src, html_name_start)
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let element = scan_html_element(src)?;
        Some(custom_token("htmlInline", &element.raw))
    }
}

pub(crate) struct HtmlBlock;

impl TokenizerExtension for HtmlBlock {
    fn name(&self) -> &str {
        "htmlBlock"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        line_start(src, |rest| starts_tag(rest, html_name_start))
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let element = scan_html_element(src)?;
        // Known block elements are always claimed. Any other element only
        // when nothing but blanks follows it on its line.
        let after = &src[element.raw.len()..];
        let alone = after
            .bytes()
            .find(|&b| !matches!(b, b' ' | b'\t' | b'\r'))
            .is_none_or(|b| b == b'\n');
        if is_block_html_tag(&element.name.to_ascii_lowercase()) || alone {
            return Some(custom_token("htmlBlock", &element.raw));
        }
        None
    }
}

/// `/^import\s/` and the same for `export`.
fn keyword_then_space(rest: &str, keyword: &str) -> bool {
    rest.strip_prefix(keyword)
        .and_then(|tail| tail.chars().next())
        .is_some_and(is_js_space)
}

/// `^KEYWORD\s[^\n]*`: the keyword, one white-space character (which may be
/// a newline) and the rest of that line.
fn keyword_line<'a>(src: &'a str, keyword: &str) -> Option<&'a str> {
    let tail = src.strip_prefix(keyword)?;
    let space = tail.chars().next().filter(|&ch| is_js_space(ch))?;
    let line_from = keyword.len() + space.len_utf8();
    let end = src[line_from..]
        .find('\n')
        .map_or(src.len(), |at| line_from + at);
    Some(&src[..end])
}

/// Extends `raw` line by line (`^\n[^\n]*`) while `unbalanced` holds.
fn extend_lines(src: &str, mut end: usize, unbalanced: impl Fn(&str) -> bool) -> &str {
    while unbalanced(&src[..end]) && src[end..].starts_with('\n') {
        end = src[end + 1..]
            .find('\n')
            .map_or(src.len(), |at| end + 1 + at);
    }
    &src[..end]
}

pub(crate) struct MdxImport;

impl TokenizerExtension for MdxImport {
    fn name(&self) -> &str {
        "mdxImport"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        line_start(src, |rest| keyword_then_space(rest, "import"))
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let first = keyword_line(src, "import")?;
        // Multi-line named imports: extend until braces balance.
        let raw = extend_lines(src, first.len(), |raw| {
            raw.matches('{').count() > raw.matches('}').count()
        });
        Some(custom_token("mdxImport", raw))
    }
}

pub(crate) struct MdxRawBlock;

impl TokenizerExtension for MdxRawBlock {
    fn name(&self) -> &str {
        "mdxRawBlock"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        line_start(src, |rest| {
            rest.starts_with('{') || keyword_then_space(rest, "export")
        })
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        if src.starts_with('{') {
            // Block-level expression: the balanced brace group, ignoring
            // strings, as the TypeScript does.
            let mut depth = 0i64;
            for (i, b) in src.bytes().enumerate() {
                if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        return Some(custom_token("mdxRawBlock", &src[..=i]));
                    }
                }
            }
            return None;
        }
        let first = keyword_line(src, "export")?;
        let raw = extend_lines(src, first.len(), |raw| {
            let opens = raw.bytes().filter(|b| matches!(b, b'{' | b'(')).count();
            let closes = raw.bytes().filter(|b| matches!(b, b'}' | b')')).count();
            opens > closes
        });
        Some(custom_token("mdxRawBlock", raw))
    }
}

pub(crate) struct MdxRawInline;

impl TokenizerExtension for MdxRawInline {
    fn name(&self) -> &str {
        "mdxRawInline"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        search_tag(src, |b| b.is_ascii_uppercase())
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let block = scan_jsx_block(src)?;
        Some(custom_token("mdxRawInline", &block.raw))
    }
}

/// One slot of a component token: its name (`None` for the default slot)
/// and its parts, each either lexed markdown (an index into the token's
/// `nested` lists) or the verbatim source of a raw element.
#[derive(Clone, Debug)]
pub(crate) struct SlotTokenData {
    pub name: Option<String>,
    pub parts: Vec<SlotPart>,
}

#[derive(Clone, Debug)]
pub(crate) enum SlotPart {
    Tokens(usize),
    Source(String),
}

#[derive(Clone, Debug)]
pub(crate) struct MdxComponentData {
    pub block: JsxBlock,
    pub slots: Vec<SlotTokenData>,
}

pub(crate) struct MdxComponent;

impl TokenizerExtension for MdxComponent {
    fn name(&self) -> &str {
        "mdxComponent"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        line_start(src, |rest| starts_tag(rest, |b| b.is_ascii_uppercase()))
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let block = scan_jsx_block(src)?;
        let buckets = split_slots(block.children.as_deref());
        let mut nested: Vec<Vec<Token>> = Vec::new();
        let mut lex = |text: &str, nested: &mut Vec<Vec<Token>>| {
            nested.push(lexer.block_tokens(js_trim(&dedent(text))));
            SlotPart::Tokens(nested.len() - 1)
        };
        // Only slots with content parse into sections; declared-but-empty
        // slots are added later by slot sync once schemas load.
        let mut slots = Vec::new();
        if !js_trim(&buckets.default_content).is_empty() {
            let part = lex(&buckets.default_content, &mut nested);
            slots.push(SlotTokenData {
                name: None,
                parts: vec![part],
            });
        }
        for named in &buckets.named {
            let parts = named
                .pieces
                .iter()
                .map(|piece| match piece.kind {
                    SlotPieceKind::Markdown => lex(&piece.text, &mut nested),
                    SlotPieceKind::Raw => SlotPart::Source(piece.text.clone()),
                })
                .collect();
            slots.push(SlotTokenData {
                name: Some(named.name.clone()),
                parts,
            });
        }
        let mut token = custom_token("mdxComponent", &block.raw);
        token.nested = nested;
        token.custom = Some(Arc::new(MdxComponentData { block, slots }));
        Some(token)
    }
}

/// `\d+|[ivxlcdmIVXLCDM]+|[a-zA-Z]{1,2}` from `@tiptap/extension-list`.
const MARKER: &str = r"\d+|[ivxlcdmIVXLCDM]+|[a-zA-Z]{1,2}";

fn ordered_item_regex() -> &'static regex::Regex {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        super::js::js_regex(&format!(r"^(\s*)({MARKER})([.)])\s+(.*)$"))
    });
    &RE
}

fn ordered_start_regex() -> &'static regex::Regex {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| super::js::js_regex(&format!(r"^(\s*)({MARKER})([.)])\s+")));
    &RE
}

/// TipTap's ordered list values travel on the token: the list's start
/// (a JavaScript number) and its marker type (`a`, `A`, `i`, `I`).
#[derive(Clone, Debug)]
pub(crate) struct OrderedListData {
    pub start: f64,
    pub type_marker: Option<String>,
}

struct OrderedListItem {
    indent: usize,
    number: f64,
    kind: Option<String>,
    content_lines: Vec<String>,
    raw: String,
}

/// TipTap's ordered-list tokenizer. It claims any run of lines that start
/// with a number, a roman numeral or one or two letters followed by `.` or
/// `)`, before marked's own list rule sees them.
pub(crate) struct OrderedList;

impl TokenizerExtension for OrderedList {
    fn name(&self) -> &str {
        "orderedList"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        ordered_start_regex().find(src).map(|m| m.start())
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let lines: Vec<&str> = src.split('\n').collect();
        let (items, consumed) = collect_ordered_list_items(&lines);
        if items.is_empty() {
            return None;
        }
        let built = build_nested_structure(&items, 0, lexer);
        if built.is_empty() {
            return None;
        }
        let first = &items[0];
        let start = if first.number == 0.0 || first.number.is_nan() {
            1.0
        } else {
            first.number
        };
        Some(ordered_list_token(
            start,
            first.kind.clone(),
            built,
            lines[..consumed].join("\n"),
        ))
    }
}

fn ordered_list_token(start: f64, kind: Option<String>, items: Vec<Token>, raw: String) -> Token {
    Token {
        kind: "list".into(),
        raw,
        ordered: Some(true),
        items: Some(items),
        tokens: Some(Vec::new()),
        custom: Some(Arc::new(OrderedListData {
            start,
            type_marker: kind,
        })),
        ..Token::default()
    }
}

fn collect_ordered_list_items(lines: &[&str]) -> (Vec<OrderedListItem>, usize) {
    let mut items = Vec::new();
    let mut index = 0;
    let mut consumed = 0;
    while index < lines.len() {
        let Some(caps) = ordered_item_regex().captures(lines[index]) else {
            break;
        };
        let indent_text = caps.get(1).map_or("", |m| m.as_str());
        let marker = caps.get(2).map_or("", |m| m.as_str());
        let content = caps.get(4).map_or("", |m| m.as_str());
        let indent = utf16_len(indent_text);
        let digits = marker.bytes().all(|b| b.is_ascii_digit());
        let (number, kind) = if digits {
            (parse_int(marker), None)
        } else {
            (marker_to_start(marker), detect_marker_type(marker))
        };

        let mut content_lines = vec![content.to_string()];
        let mut item_lines = vec![lines[index]];
        let mut next = index + 1;
        let mut saw_blank = false;
        while next < lines.len() {
            let line = lines[next];
            if ordered_item_regex().is_match(line) {
                break;
            }
            if js_trim(line).is_empty() {
                item_lines.push(line);
                content_lines.push(String::new());
                saw_blank = true;
            } else if line.chars().next().is_some_and(is_js_space) {
                // Strip only the indentation that is present, so an
                // under-indented line keeps its first character.
                let leading = utf16_len(line) - utf16_len(js_trim_start(line));
                let content_indent = indent + utf16_len(marker) + 1;
                item_lines.push(line);
                content_lines.push(slice_utf16_from(line, leading.min(content_indent)).to_string());
            } else {
                if saw_blank {
                    break;
                }
                item_lines.push(line);
                content_lines.push(line.to_string());
            }
            next += 1;
        }
        items.push(OrderedListItem {
            indent,
            number,
            kind,
            content_lines,
            raw: item_lines.join("\n"),
        });
        consumed = next;
        index = next;
    }
    (items, consumed)
}

/// `parseInt(digits, 10)` as a JavaScript number.
fn parse_int(digits: &str) -> f64 {
    digits.parse::<f64>().unwrap_or(f64::NAN)
}

fn is_ordered_marker_line(line: &str) -> bool {
    ordered_item_regex().is_match(js_trim_start(line))
}

fn is_block_content_line(line: &str) -> bool {
    let trimmed = js_trim_start(line);
    let bullet = trimmed
        .strip_prefix(['-', '+', '*'])
        .and_then(|rest| rest.chars().next())
        .is_some_and(is_js_space);
    bullet
        || is_ordered_marker_line(trimmed)
        || trimmed.starts_with('>')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
}

fn split_item_content(content_lines: &[String]) -> (Vec<&str>, Vec<&str>) {
    let mut paragraph = Vec::new();
    let mut block = Vec::new();
    let mut boundary = false;
    for line in content_lines {
        if boundary {
            block.push(line.as_str());
        } else if js_trim(line).is_empty() || (!paragraph.is_empty() && is_block_content_line(line))
        {
            boundary = true;
            block.push(line.as_str());
        } else {
            paragraph.push(line.as_str());
        }
    }
    (paragraph, block)
}

fn build_nested_structure(
    items: &[OrderedListItem],
    base_indent: usize,
    lexer: &mut Lexer,
) -> Vec<Token> {
    let mut result = Vec::new();
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        if item.indent != base_indent {
            // Deeper items are handled by a recursive call; one that is
            // shallower than its siblings' level is skipped, as in TipTap.
            index += 1;
            continue;
        }
        let (paragraph_lines, block_lines) = split_item_content(&item.content_lines);
        let main_text = js_trim(&paragraph_lines.join("\n")).to_string();
        let mut tokens = Vec::new();
        if !main_text.is_empty() {
            let inline = lexer.inline_tokens(&main_text);
            tokens.push(Token {
                kind: "paragraph".into(),
                raw: main_text,
                tokens: Some(inline),
                ..Token::default()
            });
        }
        let additional = js_trim(&block_lines.join("\n")).to_string();
        if !additional.is_empty() {
            tokens.extend(lexer.block_tokens(&additional));
        }
        let mut look = index + 1;
        while look < items.len() && items[look].indent > base_indent {
            look += 1;
        }
        let nested_items = &items[index + 1..look];
        if let Some(next_indent) = nested_items.iter().map(|i| i.indent).min() {
            let nested = build_nested_structure(nested_items, next_indent, lexer);
            let raw = nested_items
                .iter()
                .map(|i| i.raw.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            tokens.push(ordered_list_token(
                nested_items[0].number,
                nested_items[0].kind.clone(),
                nested,
                raw,
            ));
        }
        result.push(Token {
            kind: "list_item".into(),
            raw: item.raw.clone(),
            tokens: Some(tokens),
            ..Token::default()
        });
        index = look;
    }
    result
}

const ROMAN: &[(u32, &str)] = &[
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

pub(crate) fn to_roman(mut num: u64) -> String {
    let mut out = String::new();
    for &(value, numeral) in ROMAN {
        while num >= u64::from(value) {
            out.push_str(numeral);
            num -= u64::from(value);
        }
    }
    out
}

fn from_roman(roman: &str) -> u64 {
    let lower = roman.to_ascii_lowercase();
    let mut index = 0;
    let mut result = 0u64;
    while index < lower.len() {
        match ROMAN
            .iter()
            .find(|(_, numeral)| lower[index..].starts_with(numeral))
        {
            Some(&(value, numeral)) => {
                result += u64::from(value);
                index += numeral.len();
            }
            None => return 0,
        }
    }
    result
}

fn is_valid_roman(marker: &str) -> bool {
    if marker.is_empty() || !marker.bytes().all(|b| b"ivxlcdmIVXLCDM".contains(&b)) {
        return false;
    }
    let value = from_roman(marker);
    if value == 0 {
        return false;
    }
    let expected = if marker == marker.to_ascii_lowercase() {
        to_roman(value)
    } else {
        to_roman(value).to_ascii_uppercase()
    };
    expected == marker
}

fn detect_marker_type(marker: &str) -> Option<String> {
    if marker.is_empty() || marker.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if is_valid_roman(marker) {
        let lower = marker == marker.to_ascii_lowercase();
        return Some(if lower { "i" } else { "I" }.into());
    }
    let short = (1..=2).contains(&marker.len());
    if short && marker.bytes().all(|b| b.is_ascii_lowercase()) {
        return Some("a".into());
    }
    if short && marker.bytes().all(|b| b.is_ascii_uppercase()) {
        return Some("A".into());
    }
    None
}

fn from_alpha(marker: &str) -> u64 {
    let lower = marker.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    match bytes {
        [one] => u64::from(one - b'a') + 1,
        [first, second] => (u64::from(first - b'a') + 1) * 26 + u64::from(second - b'a') + 1,
        _ => 0,
    }
}

fn marker_to_start(marker: &str) -> f64 {
    if !marker.is_empty() && marker.bytes().all(|b| b.is_ascii_digit()) {
        return parse_int(marker);
    }
    match detect_marker_type(marker).as_deref() {
        Some("i" | "I") => from_roman(marker) as f64,
        Some("a" | "A") => {
            let start = from_alpha(marker);
            if start > 0 {
                start as f64
            } else {
                1.0
            }
        }
        // `parseInt` of letters is NaN, which TipTap turns into 1.
        _ => 1.0,
    }
}

/// `ALPHA_NUMERALS[index]`, which is `undefined` out of range.
fn alpha_at(index: f64) -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    if index.fract() == 0.0 && (0.0..26.0).contains(&index) {
        (ALPHA[index as usize] as char).to_string()
    } else {
        "undefined".into()
    }
}

fn to_roman_alpha(num: f64) -> String {
    if num <= 26.0 {
        return alpha_at(num - 1.0);
    }
    let first = ((num - 1.0) / 26.0).floor() - 1.0;
    let second = (num - 1.0) % 26.0;
    if first < 0.0 {
        return alpha_at(second);
    }
    format!("{}{}", alpha_at(first), alpha_at(second))
}

/// `toRoman` on a JavaScript number.
fn to_roman_f64(num: f64) -> String {
    let mut remaining = num;
    let mut out = String::new();
    for &(value, numeral) in ROMAN {
        while remaining >= f64::from(value) {
            out.push_str(numeral);
            remaining -= f64::from(value);
        }
    }
    out
}

/// `getListMarker(type, index, '. ')`.
pub(crate) fn list_marker(kind: Option<&str>, index: f64) -> String {
    let position = index + 1.0;
    let marker = match kind {
        Some("a") => to_roman_alpha(position),
        Some("A") => to_roman_alpha(position).to_uppercase(),
        Some("i") => to_roman_f64(position),
        Some("I") => to_roman_f64(position).to_ascii_uppercase(),
        _ => super::serialize::js_number_string(position),
    };
    format!("{marker}. ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(detect_marker_type("iv").as_deref(), Some("i"));
        assert_eq!(detect_marker_type("IV").as_deref(), Some("I"));
        assert_eq!(detect_marker_type("iiii"), None);
        assert_eq!(detect_marker_type("b").as_deref(), Some("a"));
        assert_eq!(detect_marker_type("Mr"), None);
        assert_eq!(marker_to_start("ab"), 28.0);
        assert_eq!(marker_to_start("Mr"), 1.0);
        assert_eq!(list_marker(Some("a"), 27.0), "ab. ");
        assert_eq!(list_marker(Some("I"), 3.0), "IV. ");
        assert_eq!(list_marker(None, 0.0), "1. ");
    }
}
