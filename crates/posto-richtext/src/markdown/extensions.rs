//! The custom `marked` tokenizers TipTap registers: the ordered-list one from
//! `@tiptap/extension-list`, and the desktop editor's own ones from
//! `EditableImage.tsx`, `HtmlNodes.tsx` and `MdxNodes.tsx`.

use super::braces::{block_expression_length, MdxBraces};
use super::js::{is_js_space, js_re, js_trim, js_trim_end, js_trim_start};
use super::marked::{Level, Lexer, Token, TokenizerExtension};
use super::sources::Sources;
use super::templates::{self, TemplateBlock};
use posto_core::mdx::{
    dedent, is_block_html_tag, scan_html_element, scan_jsx_block, split_slots, JsxBlock,
    SlotPieceKind,
};
use posto_core::{BodySyntax, TemplateSyntax};
use std::sync::Arc;

/// The extensions in TipTap's registration order (sorted extension list),
/// which is the order `marked.use()` sees them.
fn registered(syntax: BodySyntax) -> Vec<Arc<dyn TokenizerExtension>> {
    let mut list: Vec<Arc<dyn TokenizerExtension>> = vec![
        Arc::new(OrderedList),
        Arc::new(Footnote),
        Arc::new(BlockImage),
        Arc::new(HtmlBlock),
        Arc::new(HtmlInline),
    ];
    if !syntax.templates.is_none() {
        list.push(Arc::new(TemplateBlock(syntax.templates)));
    }
    if syntax.is_mdx() {
        list.push(Arc::new(MdxImport));
        list.push(Arc::new(MdxComponent));
        list.push(Arc::new(MdxRawBlock));
        list.push(Arc::new(MdxRawInline));
        list.push(Arc::new(MdxBraces));
    }
    list
}

/// A lexer for bodies with this syntax.
pub(crate) fn lexer(syntax: BodySyntax) -> Lexer {
    let mut lexer = Lexer::new(registered(syntax));
    lexer.templates = syntax.templates;
    lexer.keeps_empty_lines = true;
    lexer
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

/// How far in a block starts. Four spaces make code.
fn block_indent(src: &str) -> usize {
    let indent = src.len() - src.trim_start_matches(' ').len();
    if indent > 3 {
        0
    } else {
        indent
    }
}

/// Where the next line that matches starts, so a paragraph ends before it.
///
/// `marked` leaves out the source's first character, so the start of `src` is
/// never the start of a line. TypeScript takes it for one, which cut the link
/// around an image in two after its `[`.
fn line_start(src: &str, matches_at: impl Fn(&str) -> bool) -> Option<usize> {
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
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        if !src.starts_with("![") {
            return None;
        }
        let re = js_re!(
            r#"^!\[([^\[\]]*)\]\((<[^<>\n]+>|\S+?)(?:\s+(?:"((?:\\"|[^"])*)"|'([^']*)'|\(([^)]*)\)))?\)[ \t]*(?:\n|$)"#
        );
        // Its address can be a template, which can have spaces in it.
        let paragraph = &src[..src.find("\n\n").map_or(src.len(), |end| end + 1)];
        let mut sources = Sources::default();
        let masked = templates::mask(paragraph, lexer.templates, &mut sources);
        let caps = re.captures(masked.as_deref().unwrap_or(paragraph))?;
        let group = |i: usize| caps.get(i).map(|m| sources.unmask(m.as_str().to_string()));
        // Differs from the TypeScript on purpose: two images with nothing
        // between them matched there as one, with a path running through both.
        if caps.get(2)?.as_str().contains("![") {
            return None;
        }
        let mut token = custom_token("blockImage", &group(0)?);
        token.text = group(1);
        token.href = group(2).map(|href| {
            let bare = href
                .strip_prefix('<')
                .and_then(|href| href.strip_suffix('>'));
            bare.map(str::to_string).unwrap_or(href)
        });
        token.title = group(3)
            .map(|title| title.replace("\\\"", "\""))
            .or_else(|| group(4))
            .or_else(|| group(5));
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
        line_start(src, |rest| {
            starts_tag(&rest[block_indent(rest)..], html_name_start)
        })
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        let indent = block_indent(src);
        let element = scan_html_element(&src[indent..])?;
        // Known block elements are always claimed. Any other element only
        // when nothing but blanks follows it on its line.
        let raw = &src[..indent + element.raw.len()];
        let after = &src[raw.len()..];
        let alone = after
            .bytes()
            .find(|&b| !matches!(b, b' ' | b'\t' | b'\r'))
            .is_none_or(|b| b == b'\n');
        if is_block_html_tag(&element.name.to_ascii_lowercase()) || alone {
            return Some(custom_token("htmlBlock", raw));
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
            block_expression_length(rest).is_some() || keyword_then_space(rest, "export")
        })
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        if src.starts_with('{') {
            // TypeScript also takes the expression a paragraph starts with.
            let length = block_expression_length(src)?;
            return Some(custom_token("mdxRawBlock", &src[..length]));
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
        line_start(src, |rest| {
            starts_tag(&rest[block_indent(rest)..], |b| b.is_ascii_uppercase())
        })
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let indent = block_indent(src);
        let block = scan_jsx_block(&src[indent..])?;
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
        let mut token = custom_token("mdxComponent", &src[..indent + block.raw.len()]);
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

/// TipTap's ordered list values travel on the token: the list's start
/// (a JavaScript number) and its marker type (`a`, `A`, `i`, `I`).
#[derive(Clone, Debug)]
pub(crate) struct OrderedListData {
    pub start: f64,
    pub type_marker: Option<String>,
}

/// Ordered lists. Like TipTap's tokenizer it claims any run of lines that
/// start with a number, a roman numeral or one or two letters followed by `.`
/// or `)`, before marked's own list rule sees them.
///
/// It differs in how it finds what belongs to an item, where TipTap lost or
/// moved content:
/// - Numbered lines inside an item's code or bullets stay there.
/// - Code keeps its own indentation, however far the item is indented.
/// - A bullet, quote, heading or code at the start of a line ends the list,
///   as it does on the published page.
/// - Words like "Mr." don't start a list.
///
/// Files saved by the TypeScript editor have nested content two spaces in,
/// which is too little for Markdown but still read as nested here.
pub(crate) struct OrderedList;

impl TokenizerExtension for OrderedList {
    fn name(&self) -> &str {
        "orderedList"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    /// Never cuts a paragraph short: `marked` ends one before a list itself.
    fn start(&self, _src: &str) -> Option<usize> {
        None
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let first = OrderedMarker::read(src.split('\n').next()?)?;
        let lines: Vec<&str> = src.split('\n').collect();
        let mut items = Vec::new();
        let mut at = 0;
        while let Some(marker) = lines.get(at).copied().and_then(OrderedMarker::read) {
            let end = at + 1 + item_body_length(&marker, &lines[at + 1..], lexer.templates);
            let raw = lines[at..end].join("\n");
            let checkbox = js_re!(r"^\[([ xX])\] +(\S.*)$").captures(marker.text);
            let (checked, text) = match &checkbox {
                Some(caps) => (
                    Some(&caps[1] != " "),
                    caps.get(2).map_or("", |m| m.as_str()),
                ),
                None => (None, marker.text),
            };
            let marker = OrderedMarker { text, ..marker };
            items.push(Token {
                kind: "list_item".into(),
                raw,
                task: Some(checked.is_some()),
                checked,
                tokens: Some(item_tokens(&marker, &lines[at + 1..end], lexer)),
                ..Token::default()
            });
            at = end;
        }
        let start = if first.number.is_nan() {
            1.0
        } else {
            first.number
        };
        Some(Token {
            kind: "list".into(),
            raw: lines[..at].join("\n"),
            ordered: Some(true),
            start: Some(start as u64),
            type_marker: first.kind.clone(),
            items: Some(items),
            tokens: Some(Vec::new()),
            custom: Some(Arc::new(OrderedListData {
                start,
                type_marker: first.kind,
            })),
            ..Token::default()
        })
    }
}

/// Footnotes, `[^1]: Like this.`, which marked takes for a link's address when
/// they're one word long. One that is a paragraph can be edited like any other.
/// One that holds more than that keeps its source.
pub(crate) struct Footnote;

impl TokenizerExtension for Footnote {
    fn name(&self) -> &str {
        "footnote"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, _src: &str) -> Option<usize> {
        None
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let starts = |line: &str| js_re!(r"^ {0,3}\[\^[^\s\[\]]+\]:").is_match(line);
        if !starts(src) {
            return None;
        }
        let lines: Vec<&str> = src.split('\n').collect();
        let blank = |line: &&str| js_trim(line).is_empty();
        // Several in a row are one paragraph here.
        let text = lines
            .iter()
            .position(|line| blank(line) || (is_block_content_line(line) && indentation(line) < 4))
            .unwrap_or(lines.len());
        let mut end = text;
        let mut nested = lines[1..text]
            .iter()
            .any(|line| is_block_content_line(line));
        while let Some(more) = lines[end..].iter().position(|line| !blank(line)) {
            if indentation(lines[end + more]) < 4 {
                break;
            }
            nested = true;
            end += more + 1;
            // Lines of text can start anywhere.
            let ends_text =
                |line: &&str| blank(line) || starts(line) || is_block_content_line(line);
            let lines = &lines[end..];
            end += lines.iter().position(ends_text).unwrap_or(lines.len());
        }
        let raw = lines[..end].join("\n");
        if nested {
            return Some(custom_token("footnote", &raw));
        }
        // Later, as it can use definitions further down.
        let inline = lexer.inline(&raw);
        Some(Token {
            kind: "paragraph".into(),
            text: Some(raw.clone()),
            tokens: Some(inline),
            raw,
            ..Token::default()
        })
    }
}

/// The first line of an item.
struct OrderedMarker<'a> {
    /// Columns before the marker.
    indent: usize,
    /// Columns from the marker to the text.
    width: usize,
    number: f64,
    kind: Option<String>,
    text: &'a str,
}

impl<'a> OrderedMarker<'a> {
    fn read(line: &'a str) -> Option<Self> {
        let caps = ordered_item_regex().captures(line)?;
        let marker = caps.get(2)?;
        let text = caps.get(4)?;
        let digits = marker.as_str().bytes().all(|b| b.is_ascii_digit());
        let (number, kind) = if digits {
            (parse_int(marker.as_str()), None)
        } else {
            // "Mr.", "Dr." and the like start a sentence.
            let kind = detect_marker_type(marker.as_str())?;
            (marker_to_start(marker.as_str()), Some(kind))
        };
        Some(Self {
            indent: columns(&line[..marker.start()]),
            width: columns(&line[..text.start()]) - columns(&line[..marker.start()]),
            number,
            kind,
            text: text.as_str(),
        })
    }
}

/// The columns white space takes up, with tab stops every four.
fn columns(text: &str) -> usize {
    text.chars().fold(0, |at, ch| match ch {
        '\t' => at + 4 - at % 4,
        _ => at + 1,
    })
}

fn indentation(line: &str) -> usize {
    columns(&line[..line.len() - js_trim_start(line).len()])
}

/// `line` without its first `count` columns of white space.
fn outdent(line: &str, count: usize) -> String {
    let mut at = 0;
    for (index, ch) in line.char_indices() {
        if at >= count || !is_js_space(ch) {
            return " ".repeat(at.saturating_sub(count)) + &line[index..];
        }
        at = columns(&line[..index + ch.len_utf8()]);
    }
    String::new()
}

/// The marker run of a code fence, when `line` starts with one.
fn fence(line: &str) -> Option<&str> {
    let line = js_trim_start(line);
    ["`", "~"].into_iter().find_map(|mark| {
        let rest = line.trim_start_matches(mark);
        let run = &line[..line.len() - rest.len()];
        (run.len() >= 3 && !(mark == "`" && rest.contains('`'))).then_some(run)
    })
}

/// Keeps track of whether the lines given to it are inside fenced code.
#[derive(Default)]
struct Fences<'a>(Option<&'a str>);

impl<'a> Fences<'a> {
    fn advance(&mut self, line: &'a str) {
        match self.0 {
            Some(open) => {
                let line = js_trim(line);
                if line.starts_with(open) && line.trim_start_matches(&open[..1]).is_empty() {
                    self.0 = None;
                }
            }
            None => self.0 = fence(line),
        }
    }
    fn open(&self) -> bool {
        self.0.is_some()
    }
}

/// How far in a line must be to belong to an item. Markdown asks for the
/// width of the marker; the TypeScript editor wrote two spaces.
const NESTED: usize = 2;

/// How many of the lines after an item's first one belong to it.
fn item_body_length(marker: &OrderedMarker, lines: &[&str], templates: TemplateSyntax) -> usize {
    let mut fences = Fences::default();
    fences.advance(marker.text);
    // Whether a line further out could continue the text above it.
    let mut text = !fences.open() && !is_heading_or_rule(marker.text);
    for (index, line) in lines.iter().enumerate() {
        if js_trim(line).is_empty() {
            text = false;
        } else if indentation(line) >= marker.indent + NESTED {
            let code = fences.open();
            fences.advance(line);
            text = !code && !fences.open() && !is_heading_or_rule(line);
        } else if !text || is_block_content_line(line) || is_tag_line(line, templates) {
            // The next item, or the end of the list.
            return index;
        }
    }
    lines.len()
}

/// Whether the line at the start of `src` is a tag around lists rather than
/// text in one. Tags are gone by the time Markdown is read.
pub(super) fn is_tag_line(src: &str, templates: TemplateSyntax) -> bool {
    src.starts_with("{%") && templates::starts_block(src, templates)
}

fn is_heading_or_rule(line: &str) -> bool {
    js_re!(r"^\s*(#{1,6}(\s|$)|([-*_])(\s*[-*_]){2,}\s*$)").is_match(line)
}

fn is_block_content_line(line: &str) -> bool {
    let trimmed = js_trim_start(line);
    let bullet = trimmed
        .strip_prefix(['-', '+', '*'])
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(is_js_space));
    bullet
        || is_heading_or_rule(trimmed)
        || OrderedMarker::read(trimmed).is_some()
        || trimmed.starts_with('>')
        || fence(trimmed).is_some()
}

/// An item's blocks: the first paragraph, which starts beside the marker,
/// then whatever follows.
fn item_tokens(marker: &OrderedMarker, body: &[&str], lexer: &mut Lexer) -> Vec<Token> {
    let nested =
        |line: &&&str| !js_trim(line).is_empty() && indentation(line) >= marker.indent + NESTED;
    let indent = body
        .iter()
        .filter(nested)
        .map(|line| indentation(line))
        .min()
        .unwrap_or(0)
        .min(marker.indent + marker.width);
    let body: Vec<String> = body.iter().map(|line| outdent(line, indent)).collect();

    let mut tokens = Vec::new();
    let mut blocks = 0;
    let mut first = vec![marker.text];
    let template_at = |lines: &[&str]| {
        lines[0].trim_start().starts_with('{')
            && templates::starts_block(&lines.join("\n"), lexer.templates)
    };
    let lines: Vec<&str> = first
        .iter()
        .copied()
        .chain(body.iter().map(String::as_str))
        .collect();
    if !is_block_content_line(marker.text) && !template_at(&lines) {
        blocks = (0..body.len())
            .find(|&at| {
                js_trim(&body[at]).is_empty()
                    || is_block_content_line(&body[at])
                    || template_at(&lines[at + 1..])
            })
            .unwrap_or(body.len());
        first.extend(body[..blocks].iter().map(String::as_str));
        let text = js_trim(&first.join("\n")).to_string();
        if !text.is_empty() {
            let inline = lexer.inline(&text);
            tokens.push(Token {
                kind: "paragraph".into(),
                raw: text,
                tokens: Some(inline),
                ..Token::default()
            });
        }
        first.clear();
    }
    let rest: Vec<&str> = first
        .into_iter()
        .chain(body[blocks..].iter().map(String::as_str))
        .skip_while(|line| js_trim(line).is_empty())
        .collect();
    let rest = rest.join("\n");
    let rest = js_trim_end(&rest);
    if !rest.is_empty() {
        tokens.extend(lexer.block_tokens(rest));
    }
    tokens
}

/// `parseInt(digits, 10)` as a JavaScript number.
fn parse_int(digits: &str) -> f64 {
    digits.parse::<f64>().unwrap_or(f64::NAN)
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
