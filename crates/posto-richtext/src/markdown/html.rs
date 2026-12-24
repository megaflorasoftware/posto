//! `MarkdownManager.parseHTMLToken`: HTML that marked lexes as `html` (the
//! custom HTML tokenizers didn't claim it: comments, unclosed or stray
//! tags).
//!
//! TipTap keeps unknown tags as literal text and hands everything else to
//! the browser's DOMParser and ProseMirror's schema parse rules. This module
//! models both for what reaches it: a small HTML tree builder (void
//! elements, implied `</p>` and `</li>`, end tags closing what they enclose)
//! and ProseMirror's `DOMParser` for the editor's schema (block wrapping,
//! white-space collapsing, required content filled in).

use super::js::{is_js_space, js_trim};
use super::json::{JMark, JNode};
use super::marked::Token;
use posto_core::seo::head::{decode_html, decode_html_attribute};
use serde_json::{Map, Value};

/// TipTap's allowlist of standard HTML and SVG tag names.
const STANDARD_HTML_TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "bdi",
    "bdo",
    "blockquote",
    "body",
    "br",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "datalist",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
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
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "map",
    "mark",
    "menu",
    "meta",
    "meter",
    "nav",
    "noscript",
    "object",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "param",
    "picture",
    "pre",
    "progress",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "script",
    "search",
    "section",
    "select",
    "slot",
    "small",
    "source",
    "span",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "svg",
    "circle",
    "clippath",
    "defs",
    "ellipse",
    "foreignobject",
    "g",
    "image",
    "line",
    "lineargradient",
    "mask",
    "path",
    "polygon",
    "polyline",
    "radialgradient",
    "rect",
    "stop",
    "switch",
    "symbol",
    "textpath",
    "tspan",
    "use",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "track",
    "u",
    "ul",
    "var",
    "video",
    "wbr",
];

/// Tags in the registered extensions' `parseDOM` rules that aren't in the
/// list above.
const SCHEMA_TAGS: &[&str] = &["strike"];

/// `/<\/?([a-zA-Z][\w-]*)/g` names, lowercased.
fn tag_names(html: &str) -> Vec<String> {
    let bytes = html.as_bytes();
    let mut names = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let mut start = i + 1;
            if bytes.get(start) == Some(&b'/') {
                start += 1;
            }
            if bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
                let len = bytes[start..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
                    .count();
                names.push(html[start..start + len].to_ascii_lowercase());
                i = start + len;
                continue;
            }
        }
        i += 1;
    }
    names
}

/// `htmlContainsUnrecognizedTag`: hyphenated custom elements count as known.
fn has_unrecognized_tag(html: &str) -> bool {
    tag_names(html).iter().any(|name| {
        !name.contains('-')
            && !STANDARD_HTML_TAGS.contains(&name.as_str())
            && !SCHEMA_TAGS.contains(&name.as_str())
    })
}

pub(crate) fn parse_html_token(token: &Token) -> Option<Vec<JNode>> {
    let html = token
        .text
        .as_deref()
        .filter(|text| !text.is_empty())
        .unwrap_or(&token.raw);
    if js_trim(html).is_empty() {
        return None;
    }
    let block = token.block == Some(true);
    if has_unrecognized_tag(html) {
        // `htmlAsLiteralText`: trailing white space stripped (`/\s+$/`).
        let text = html.trim_end_matches(is_js_space);
        if text.is_empty() {
            return None;
        }
        let node = JNode::text(text);
        return Some(if block {
            vec![JNode::create("paragraph", None, Some(vec![node]))]
        } else {
            vec![node]
        });
    }
    let content = parse_fragment(html);
    if block {
        return Some(content);
    }
    match content.as_slice() {
        [only] if only.kind == "paragraph" && only.content.is_some() => only.content.clone(),
        _ => Some(content),
    }
}

/// The document the editor builds from `markdown` read as HTML, which is
/// what happens when it parses to no nodes at all.
pub(crate) fn html_document(markdown: &str) -> JNode {
    JNode::create("doc", None, Some(parse_fragment(markdown)))
}

/// `generateJSON(html, extensions).content`.
fn parse_fragment(html: &str) -> Vec<JNode> {
    let dom = build_tree(html);
    let mut parser = PmParser::new();
    parser.add_all(&dom, &[]);
    parser.finish()
}

/* --- A small HTML tree builder ------------------------------------------ */

#[derive(Debug)]
enum Dom {
    Text(String),
    Element {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<Dom>,
    },
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const RAW_TEXT: &[&str] = &[
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed",
];
/// Start tags that close an open `<p>`.
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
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
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

struct Open {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Dom>,
}

struct TreeBuilder {
    /// The root (an unnamed element) and the open elements.
    stack: Vec<Open>,
}

impl TreeBuilder {
    fn top(&mut self) -> &mut Vec<Dom> {
        let last = self.stack.len() - 1;
        &mut self.stack[last].children
    }

    fn current(&self) -> &str {
        self.stack.last().map_or("", |open| open.name.as_str())
    }

    fn text(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if let Some(Dom::Text(previous)) = self.top().last_mut() {
            previous.push_str(&text);
            return;
        }
        self.top().push(Dom::Text(text));
    }

    fn pop(&mut self) {
        if self.stack.len() > 1 {
            if let Some(open) = self.stack.pop() {
                self.top().push(Dom::Element {
                    name: open.name,
                    attrs: open.attrs,
                    children: open.children,
                });
            }
        }
    }

    fn is_open(&self, name: &str) -> bool {
        self.stack.iter().skip(1).any(|open| open.name == name)
    }

    /// An end tag: closes the element and everything open inside it, or
    /// does nothing when no such element is open.
    fn close(&mut self, name: &str) {
        if !self.is_open(name) {
            return;
        }
        while self.stack.len() > 1 {
            let done = self.current() == name;
            self.pop();
            if done {
                break;
            }
        }
    }

    fn start(&mut self, name: String, attrs: Vec<(String, String)>) {
        if CLOSES_P.contains(&name.as_str()) && self.is_open("p") {
            self.close("p");
        }
        if HEADINGS.contains(&name.as_str()) && HEADINGS.contains(&self.current()) {
            self.pop();
        }
        if name == "li" {
            // An open item closes, unless a nested list intervenes.
            let item = self.stack.iter().rposition(|o| o.name == "li");
            let list = self
                .stack
                .iter()
                .rposition(|o| o.name == "ul" || o.name == "ol");
            if let Some(item) = item {
                if list.is_none_or(|list| list < item) {
                    self.close("li");
                }
            }
        }
        if VOID.contains(&name.as_str()) {
            self.top().push(Dom::Element {
                name,
                attrs,
                children: Vec::new(),
            });
        } else {
            self.stack.push(Open {
                name,
                attrs,
                children: Vec::new(),
            });
        }
    }
}

fn build_tree(html: &str) -> Vec<Dom> {
    let mut builder = TreeBuilder {
        stack: vec![Open {
            name: String::new(),
            attrs: Vec::new(),
            children: Vec::new(),
        }],
    };
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            builder.text(decode_html(rest));
            break;
        };
        if lt > 0 {
            builder.text(decode_html(&rest[..lt]));
            rest = &rest[lt..];
            continue;
        }
        let after = &rest[1..];
        if let Some(comment) = after.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let second = after.as_bytes().get(1).copied();
        match after.as_bytes().first().copied() {
            Some(b'!' | b'?') => {
                // Doctypes, CDATA and processing instructions: bogus comments.
                rest = after.find('>').map_or("", |end| &after[end + 1..]);
            }
            Some(b'/') if second.is_some_and(|b| b.is_ascii_alphabetic()) => {
                let (name, _, consumed) = read_tag(&after[1..]);
                builder.close(&name);
                rest = &after[1 + consumed..];
            }
            Some(b'/') => {
                rest = after.find('>').map_or("", |end| &after[end + 1..]);
            }
            Some(b) if b.is_ascii_alphabetic() => {
                let (name, attrs, consumed) = read_tag(after);
                rest = &after[consumed..];
                if RAW_TEXT.contains(&name.as_str()) {
                    let close = format!("</{name}");
                    let end = rest.to_ascii_lowercase().find(&close).unwrap_or(rest.len());
                    let text = rest[..end].to_string();
                    rest = rest[end..].find('>').map_or("", |at| &rest[end + at + 1..]);
                    builder.start(name.clone(), attrs);
                    builder.text(text);
                    builder.close(&name);
                } else {
                    builder.start(name, attrs);
                }
            }
            _ => {
                builder.text("<".into());
                rest = after;
            }
        }
    }
    while builder.stack.len() > 1 {
        builder.pop();
    }
    builder
        .stack
        .pop()
        .map(|root| root.children)
        .unwrap_or_default()
}

/// Reads `name attrs... >` after the `<` (or `</`): the lowercased name,
/// the attributes and the bytes consumed, `>` included.
fn read_tag(src: &str) -> (String, Vec<(String, String)>, usize) {
    let bytes = src.as_bytes();
    let name_end = bytes
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'/' || *b == b'>')
        .unwrap_or(bytes.len());
    let name = src[..name_end].to_ascii_lowercase();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut i = name_end;
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            return (name, attrs, bytes.len());
        }
        if bytes[i] == b'>' {
            return (name, attrs, i + 1);
        }
        let start = i;
        while i < bytes.len()
            && !matches!(bytes[i], b'=' | b'>' | b'/')
            && !bytes[i].is_ascii_whitespace()
        {
            i += 1;
        }
        let key = src[start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            match bytes.get(i) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let end = src[i + 1..]
                        .find(quote as char)
                        .map_or(bytes.len(), |at| i + 1 + at);
                    value = decode_html_attribute(&src[i + 1..end]);
                    i = (end + 1).min(bytes.len());
                }
                _ => {
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'>' && !bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    value = decode_html_attribute(&src[start..i]);
                }
            }
        }
        if !key.is_empty() && !attrs.iter().any(|(k, _)| *k == key) {
            attrs.push((key, value));
        }
    }
}

/* --- ProseMirror's DOMParser for the editor schema ----------------------- */

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// `block+` (doc, blockquote).
    Blocks,
    /// `listItem+`.
    Items,
    /// `paragraph block*`.
    Item,
    /// `inline*`.
    Inline,
    /// `text*`, white space kept.
    Code,
}

struct Context {
    node: JNode,
    holds: Holds,
}

fn holds_of(kind: &str) -> Holds {
    match kind {
        "bulletList" | "orderedList" => Holds::Items,
        "listItem" => Holds::Item,
        "paragraph" | "heading" => Holds::Inline,
        "codeBlock" => Holds::Code,
        _ => Holds::Blocks,
    }
}

/// HTML white space, which ProseMirror collapses.
fn is_ws(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{0C}')
}

struct PmParser {
    stack: Vec<Context>,
}

impl PmParser {
    fn new() -> Self {
        PmParser {
            stack: vec![Context {
                node: JNode::create("doc", None, Some(Vec::new())),
                holds: Holds::Blocks,
            }],
        }
    }

    fn holds(&self) -> Holds {
        self.stack.last().map_or(Holds::Blocks, |c| c.holds)
    }

    fn content(&mut self) -> &mut Vec<JNode> {
        let last = self.stack.len() - 1;
        self.stack[last].node.content.get_or_insert_with(Vec::new)
    }

    fn open(&mut self, node: JNode) {
        let holds = holds_of(&node.kind);
        self.stack.push(Context { node, holds });
    }

    /// Closes the innermost context: trailing white space trimmed, required
    /// content filled in.
    fn close(&mut self) {
        if self.stack.len() <= 1 {
            return;
        }
        if let Some(mut context) = self.stack.pop() {
            finish_context(&mut context);
            self.content().push(context.node);
        }
    }

    fn finish(mut self) -> Vec<JNode> {
        while self.stack.len() > 1 {
            self.close();
        }
        let Some(mut root) = self.stack.pop() else {
            return Vec::new();
        };
        finish_context(&mut root);
        root.node.content.unwrap_or_default()
    }

    /// Makes room for an inline node. `false` when it would need wrapping
    /// and `cautious` is set (white space only), which ProseMirror skips.
    fn place_inline(&mut self, cautious: bool) -> bool {
        loop {
            match self.holds() {
                Holds::Inline | Holds::Code => return true,
                _ if cautious => return false,
                Holds::Blocks | Holds::Item => self.open(JNode::create("paragraph", None, None)),
                Holds::Items => self.open(JNode::create("listItem", None, None)),
            }
        }
    }

    /// Makes room for a block node of `kind`.
    fn place_block(&mut self, kind: &str) {
        loop {
            match self.holds() {
                Holds::Inline | Holds::Code if self.stack.len() > 1 => self.close(),
                Holds::Items if kind != "listItem" => {
                    self.open(JNode::create("listItem", None, None));
                }
                Holds::Item if kind != "paragraph" && self.content().is_empty() => {
                    // `paragraph block*`: a leading paragraph is filled in.
                    self.content().push(JNode::create("paragraph", None, None));
                    return;
                }
                Holds::Blocks if kind == "listItem" => {
                    self.open(JNode::create("bulletList", None, None));
                }
                _ => return,
            }
        }
    }

    fn insert_text(&mut self, text: &str, marks: &[JMark], after_br: bool) {
        let code = self.holds() == Holds::Code;
        let mut value = if code {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            let mut collapsed = String::with_capacity(text.len());
            let mut space = false;
            for ch in text.chars() {
                if is_ws(ch) {
                    if !space {
                        collapsed.push(' ');
                    }
                    space = true;
                } else {
                    collapsed.push(ch);
                    space = false;
                }
            }
            collapsed
        };
        let inline_context = matches!(self.holds(), Holds::Inline | Holds::Code);
        let blank = !value.chars().any(|ch| !is_ws(ch));
        if !inline_context && blank {
            return;
        }
        if !self.place_inline(blank) {
            return;
        }
        if !code && value.starts_with(' ') {
            let strip = match self.content().last() {
                None => true,
                Some(before) => {
                    after_br
                        || (before.is_text()
                            && before.text.as_deref().is_some_and(|t| t.ends_with(is_ws)))
                }
            };
            if strip {
                value.remove(0);
            }
        }
        if value.is_empty() {
            return;
        }
        let marks = if code { Vec::new() } else { marks.to_vec() };
        let content = self.content();
        if let Some(last) = content.last_mut() {
            if last.is_text() && last.marks == marks {
                let mut joined = last.text.take().unwrap_or_default();
                joined.push_str(&value);
                last.text = Some(joined);
                return;
            }
        }
        let mut node = JNode::text(value);
        node.marks = marks;
        content.push(node);
    }

    fn insert_leaf(&mut self, node: JNode, inline: bool) {
        if inline {
            if self.holds() == Holds::Code {
                return;
            }
            self.place_inline(false);
        } else {
            self.place_block(&node.kind);
        }
        self.content().push(node);
    }

    fn add_all(&mut self, nodes: &[Dom], marks: &[JMark]) {
        let mut after_br = false;
        for node in nodes {
            match node {
                Dom::Text(text) => self.insert_text(text, marks, after_br),
                Dom::Element {
                    name,
                    attrs,
                    children,
                } => self.add_element(name, attrs, children, marks),
            }
            after_br = matches!(node, Dom::Element { name, .. } if name == "br");
        }
    }

    fn add_block(&mut self, node: JNode, children: &[Dom], marks: &[JMark]) {
        self.place_block(&node.kind);
        let depth = self.stack.len();
        self.open(node);
        self.add_all(children, marks);
        while self.stack.len() > depth {
            self.close();
        }
    }

    fn add_element(
        &mut self,
        name: &str,
        attrs: &[(String, String)],
        children: &[Dom],
        marks: &[JMark],
    ) {
        let attr = |key: &str| -> Option<&str> {
            attrs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        match name {
            "script" | "style" | "head" | "noscript" | "object" | "title" => {}
            "p" => self.add_block(JNode::create("paragraph", None, None), children, marks),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let mut map = Map::new();
                let level = i64::from(name.as_bytes()[1] - b'0');
                map.insert("level".into(), Value::from(level));
                self.add_block(JNode::create("heading", Some(map), None), children, marks);
            }
            "blockquote" => {
                self.add_block(JNode::create("blockquote", None, None), children, marks)
            }
            "ul" => self.add_block(JNode::create("bulletList", None, None), children, marks),
            "ol" => {
                let mut map = Map::new();
                let start = attr("start").map_or(Value::from(1), parse_int);
                map.insert("start".into(), start);
                let kind = attr("type").filter(|t| !t.is_empty());
                map.insert("type".into(), kind.map_or(Value::Null, Value::from));
                self.add_block(
                    JNode::create("orderedList", Some(map), None),
                    children,
                    marks,
                );
            }
            "li" => self.add_block(JNode::create("listItem", None, None), children, marks),
            "pre" => {
                let mut map = Map::new();
                let language = first_code_language(children);
                map.insert("language".into(), language.map_or(Value::Null, Value::from));
                self.add_block(JNode::create("codeBlock", Some(map), None), children, marks);
            }
            "hr" => self.insert_leaf(JNode::create("horizontalRule", None, None), false),
            "br" => self.insert_leaf(JNode::new("hardBreak"), true),
            "img" => {
                let Some(src) = attr("src").filter(|s| !s.starts_with("data:")) else {
                    return;
                };
                let mut map = Map::new();
                map.insert("src".into(), Value::from(src));
                for key in ["alt", "title", "width", "height"] {
                    if let Some(value) = attr(key) {
                        map.insert(key.into(), Value::from(value));
                    }
                }
                // blockImage's `img[src]` rule comes first in schema order.
                self.insert_leaf(JNode::create("blockImage", Some(map), None), false);
            }
            _ => match element_mark(name, attrs) {
                Some(mark) => {
                    let mut inner = marks.to_vec();
                    if !inner.iter().any(|m| m.kind == mark.kind) {
                        inner.push(mark);
                    }
                    self.add_all(children, &inner);
                }
                // Other elements are transparent: their content is parsed
                // in place.
                None => self.add_all(children, marks),
            },
        }
    }
}

fn element_mark(name: &str, attrs: &[(String, String)]) -> Option<JMark> {
    let attr = |key: &str| {
        attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let kind = match name {
        "strong" | "b" => "bold",
        "em" | "i" => "italic",
        "s" | "del" | "strike" => "strike",
        "code" => "code",
        "a" => {
            let href = attr("href")?;
            if href
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("javascript:")
            {
                return None;
            }
            let mut map = Map::new();
            for key in ["href", "target", "rel", "class", "title"] {
                if let Some(value) = attr(key) {
                    map.insert(key.into(), Value::from(value));
                }
            }
            return Some(JMark {
                kind: "link".into(),
                attrs: Some(map),
            });
        }
        _ => return None,
    };
    Some(JMark {
        kind: kind.into(),
        attrs: None,
    })
}

/// `parseInt(value, 10)` as JSON (`NaN` becomes null, as in `JSON.stringify`).
fn parse_int(value: &str) -> Value {
    let trimmed = value.trim_start();
    let (sign, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
    digits
        .parse::<i64>()
        .map_or(Value::Null, |n| Value::from(sign * n))
}

/// TipTap's code block reads its language from the first child's
/// `language-*` class.
fn first_code_language(children: &[Dom]) -> Option<String> {
    let Some(Dom::Element { attrs, .. }) = children.first() else {
        return None;
    };
    let class = attrs.iter().find(|(k, _)| k == "class")?.1.as_str();
    class
        .split_whitespace()
        .find_map(|c| c.strip_prefix("language-"))
        .map(String::from)
}

fn finish_context(context: &mut Context) {
    let holds = context.holds;
    let content = context.node.content.get_or_insert_with(Vec::new);
    if holds != Holds::Code {
        if let Some(last) = content.last_mut().filter(|n| n.is_text()) {
            let trimmed = last
                .text
                .as_deref()
                .unwrap_or("")
                .trim_end_matches(is_ws)
                .to_string();
            if trimmed.is_empty() {
                content.pop();
            } else {
                last.text = Some(trimmed);
            }
        }
    }
    if content.is_empty() {
        match holds {
            Holds::Blocks | Holds::Item => content.push(JNode::create("paragraph", None, None)),
            Holds::Items => {
                let paragraph = JNode::create("paragraph", None, None);
                content.push(JNode::create("listItem", None, Some(vec![paragraph])));
            }
            Holds::Inline | Holds::Code => context.node.content = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(nodes: &[JNode]) -> Vec<String> {
        nodes.iter().map(|n| n.kind.clone()).collect()
    }

    #[test]
    fn unknown_tags() {
        assert!(has_unrecognized_tag("<Card>"));
        assert!(!has_unrecognized_tag("<my-el></my-el>"));
        assert!(!has_unrecognized_tag("<em>"));
        assert!(!has_unrecognized_tag("<!-- x -->"));
    }

    #[test]
    fn fragments() {
        assert_eq!(kinds(&parse_fragment("<!-- x -->")), ["paragraph"]);
        assert_eq!(kinds(&parse_fragment("<div><h1>hey</div>")), ["heading"]);
        let text = parse_fragment("<div>\n  a &amp;  b\n");
        let inline = text[0].content.as_deref().unwrap_or_default();
        assert_eq!(inline[0].text.as_deref(), Some("a & b"));
        let marked = parse_fragment("<em>hi</em> there");
        let inline = marked[0].content.as_deref().unwrap_or_default();
        assert_eq!(inline[0].marks[0].kind, "italic");
        assert_eq!(inline[1].text.as_deref(), Some(" there"));
    }
}
