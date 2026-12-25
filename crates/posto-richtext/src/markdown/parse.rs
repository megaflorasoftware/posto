//! Markdown tokens to TipTap JSON: `MarkdownManager.parse` from
//! `@tiptap/markdown` with the `parseMarkdown` hooks of the extensions the
//! desktop editor registers.

use super::entities::decode_text;
use super::extensions::{MdxComponentData, OrderedListData, SlotPart};
use super::html::parse_html_token;
use super::js::{js_re, js_trim_end};
use super::json::{JMark, JNode};
use super::marked::Token;
use super::templates::is_template;
use posto_core::mdx::parse_props;
use serde_json::{Map, Value};

const EMPTY_PARAGRAPH_MARKDOWN: &str = "&nbsp;";
const NBSP: &str = "\u{a0}";

pub(crate) struct Parser;

/// A handler's answer: TipTap's `parseMarkdown` returns a node, an array, a
/// mark to apply, or nothing.
enum Parsed {
    Nodes(Vec<JNode>),
    Mark {
        kind: &'static str,
        content: Vec<JNode>,
        attrs: Option<Map<String, Value>>,
    },
}

fn single(node: JNode) -> Option<Parsed> {
    Some(Parsed::Nodes(vec![node]))
}

fn json_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

fn opt_string(value: &Option<String>) -> Value {
    value.clone().map_or(Value::Null, Value::String)
}

impl Parser {
    /// The document's blocks, by the token they come from.
    pub fn parse_document(&mut self, tokens: &[Token]) -> Vec<Vec<JNode>> {
        self.parse_each(tokens, true)
    }

    /// `parseTokens(tokens, parseImplicitEmptyParagraphs)`.
    fn parse_tokens(&mut self, tokens: &[Token], implicit: bool) -> Vec<JNode> {
        self.parse_each(tokens, implicit)
            .into_iter()
            .flatten()
            .collect()
    }

    fn parse_each(&mut self, tokens: &[Token], implicit: bool) -> Vec<Vec<JNode>> {
        let is_block = |token: &Token| token.kind != "space";
        let first = tokens.iter().position(is_block);
        let last = tokens.iter().rposition(is_block);
        let each = tokens.iter().enumerate().map(|(index, token)| {
            if !implicit || is_block(token) {
                return self.parse_token(token, implicit).unwrap_or_default();
            }
            let separators = token.raw.replace("\r\n", "\n").matches("\n\n").count();
            let boundary =
                first.is_none_or(|first| index < first) || last.is_none_or(|last| index > last);
            let count = separators.saturating_sub(usize::from(!boundary));
            vec![JNode::create("paragraph", None, Some(Vec::new())); count]
        });
        each.collect()
    }

    /// `parseToken`: the registered handlers, then the fallbacks.
    fn parse_token(&mut self, token: &Token, implicit: bool) -> Option<Vec<JNode>> {
        if token.kind.is_empty() {
            return None;
        }
        // Text between an item's other blocks. TypeScript takes its markdown
        // for plain text, so its formatting got escaped.
        if let ("text", Some(inline)) = (token.kind.as_str(), &token.tokens) {
            let content = self.parse_inline(inline);
            return Some(vec![JNode::create("paragraph", None, Some(content))]);
        }
        // `parseListToken` only differs from the handlers when a task-list
        // extension is registered, which the desktop editor doesn't do.
        if let Some(nodes) = self.run_handlers(token) {
            return Some(nodes);
        }
        self.parse_fallback(token, implicit)
    }

    /// Tries each handler for the token type in registration order and
    /// returns the first non-empty result.
    fn run_handlers(&mut self, token: &Token) -> Option<Vec<JNode>> {
        for &handler in handlers_for(&token.kind) {
            let parsed = self.call_handler(handler, token);
            let nodes = match parsed {
                None => continue,
                Some(Parsed::Nodes(nodes)) => nodes,
                // `normalizeParseResult` unwraps a mark result to its content.
                Some(Parsed::Mark { content, .. }) => content,
            };
            if !nodes.is_empty() {
                return Some(nodes);
            }
        }
        None
    }

    fn parse_fallback(&mut self, token: &Token, implicit: bool) -> Option<Vec<JNode>> {
        match token.kind.as_str() {
            "paragraph" => {
                let content = self.parse_inline(token.tokens.as_deref().unwrap_or(&[]));
                Some(vec![JNode::create("paragraph", None, Some(content))])
            }
            "heading" => {
                let mut attrs = Map::new();
                attrs.insert("level".into(), Value::from(token.depth.unwrap_or(1).max(1)));
                let content = self.parse_inline(token.tokens.as_deref().unwrap_or(&[]));
                Some(vec![JNode::create("heading", Some(attrs), Some(content))])
            }
            "text" => Some(vec![JNode::text(decode_text(
                token.text.as_deref().unwrap_or(""),
            ))]),
            "html" => parse_html(token),
            "escape" | "mdxBraces" => {
                Some(vec![JNode::text(token.text.clone().unwrap_or_default())])
            }
            "space" => None,
            _ => token
                .tokens
                .as_ref()
                .map(|tokens| self.parse_tokens(tokens, implicit)),
        }
    }

    /// `parseInlineTokens`.
    pub(crate) fn parse_inline(&mut self, tokens: &[Token]) -> Vec<JNode> {
        let mut result: Vec<JNode> = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let token = &tokens[i];
            match token.kind.as_str() {
                "text" => result.push(JNode::text(decode_text(
                    token.text.as_deref().unwrap_or(""),
                ))),
                "escape" | "mdxBraces" => {
                    result.push(JNode::text(token.text.clone().unwrap_or_default()))
                }
                "html" => {
                    if let Some((merged, last)) = merge_split_html(tokens, i) {
                        let merged_token = Token {
                            kind: "html".into(),
                            raw: merged.clone(),
                            text: Some(merged),
                            block: Some(false),
                            ..Token::default()
                        };
                        result.extend(parse_html(&merged_token).unwrap_or_default());
                        i = last + 1;
                        continue;
                    }
                    result.extend(parse_html(token).unwrap_or_default());
                }
                "" => {}
                kind => {
                    let handler = inline_handler_for(kind);
                    match handler.map(|handler| self.call_handler(handler, token)) {
                        Some(Some(Parsed::Mark {
                            kind,
                            content,
                            attrs,
                        })) => result.extend(apply_mark(kind, content, attrs.as_ref())),
                        Some(Some(Parsed::Nodes(nodes))) => result.extend(nodes),
                        Some(None) => {}
                        None => {
                            if let Some(children) = &token.tokens {
                                let parsed = self.parse_inline(children);
                                result.extend(parsed);
                            }
                        }
                    }
                }
            }
            i += 1;
        }
        // Merge adjacent text nodes with the same marks.
        let mut i = result.len();
        while i > 1 {
            i -= 1;
            if result[i].is_text()
                && result[i - 1].is_text()
                && marks_equal(&result[i].marks, &result[i - 1].marks)
            {
                let current = result.remove(i);
                let previous = &mut result[i - 1];
                let mut text = previous.text.take().unwrap_or_default();
                text.push_str(current.text.as_deref().unwrap_or(""));
                previous.text = Some(text);
            }
        }
        result
    }

    fn call_handler(&mut self, handler: Handler, token: &Token) -> Option<Parsed> {
        let tokens = token.tokens.as_deref().unwrap_or(&[]);
        match handler {
            Handler::Paragraph => {
                if tokens.len() == 1 && tokens[0].kind == "image" {
                    // A paragraph holding only an image is a block. TypeScript
                    // leaves it inline, where the document can't have one.
                    return self.call_handler(Handler::BlockImage, &tokens[0]);
                }
                let content = self.parse_inline(tokens);
                let marker = tokens.len() == 1 && tokens[0].kind == "text" && {
                    let t = &tokens[0];
                    let text = t.text.as_deref();
                    t.raw == EMPTY_PARAGRAPH_MARKDOWN
                        || text == Some(EMPTY_PARAGRAPH_MARKDOWN)
                        || t.raw == NBSP
                        || text == Some(NBSP)
                };
                let only_marker = content.len() == 1
                    && content[0].is_text()
                    && matches!(
                        content[0].text.as_deref(),
                        Some(EMPTY_PARAGRAPH_MARKDOWN | NBSP)
                    );
                let content = if marker && only_marker {
                    Vec::new()
                } else {
                    content
                };
                single(JNode::create("paragraph", None, Some(content)))
            }
            Handler::Heading => {
                let mut attrs = Map::new();
                let level = token.depth.filter(|&d| d > 0).unwrap_or(1);
                attrs.insert("level".into(), Value::from(level));
                let content = self.parse_inline(tokens);
                single(JNode::create("heading", Some(attrs), Some(content)))
            }
            Handler::Blockquote => {
                let content = self.parse_tokens(tokens, true);
                single(JNode::create("blockquote", None, Some(content)))
            }
            Handler::BulletList => {
                if token.kind != "list" || token.ordered == Some(true) {
                    return Some(Parsed::Nodes(Vec::new()));
                }
                let items = token.items.as_deref().unwrap_or(&[]);
                let content = self.parse_tokens(items, false);
                single(JNode::create("bulletList", None, Some(content)))
            }
            Handler::OrderedList => {
                if token.kind != "list" || token.ordered != Some(true) {
                    return Some(Parsed::Nodes(Vec::new()));
                }
                let data = token
                    .custom
                    .as_ref()
                    .and_then(|c| c.downcast_ref::<OrderedListData>());
                let start = data
                    .map(|d| d.start)
                    .or(token.start.map(|s| s as f64))
                    .filter(|&s| s != 0.0 && !s.is_nan())
                    .unwrap_or(1.0);
                let kind = data.and_then(|d| d.type_marker.clone());
                let content = self.parse_list_items(token.items.as_deref().unwrap_or(&[]));
                let mut attrs = Map::new();
                if start != 1.0 {
                    attrs.insert("start".into(), json_number(start));
                }
                if let Some(kind) = kind.filter(|k| !k.is_empty()) {
                    attrs.insert("type".into(), Value::String(kind));
                }
                single(JNode::create("orderedList", Some(attrs), Some(content)))
            }
            Handler::ListItem => self.list_item(token),
            Handler::CodeBlock => {
                let indented = token.code_block_style.as_deref() == Some("indented");
                // Fences can be up to three spaces in. TypeScript drops those.
                let raw = token.raw.trim_start();
                let fenced = !indented && (raw.starts_with("```") || raw.starts_with("~~~"));
                if !fenced && !indented {
                    return Some(Parsed::Nodes(Vec::new()));
                }
                let mut attrs = Map::new();
                // What marked has for it is without its backslashes.
                let info = raw.split('\n').next().unwrap_or("");
                let info = info.trim_start_matches(['`', '~']).trim();
                let language = (fenced && !info.is_empty()).then(|| info.to_string());
                attrs.insert("language".into(), opt_string(&language));
                let text = token.text.clone().unwrap_or_default();
                let content = if text.is_empty() {
                    Vec::new()
                } else {
                    vec![JNode::text(text)]
                };
                single(JNode::create("codeBlock", Some(attrs), Some(content)))
            }
            Handler::HorizontalRule => single(JNode::create("horizontalRule", None, None)),
            Handler::HardBreak => single(JNode::new("hardBreak")),
            Handler::Text => single(JNode::text(token.text.clone().unwrap_or_default())),
            Handler::Bold => Some(Parsed::Mark {
                kind: "bold",
                content: self.parse_inline(tokens),
                attrs: None,
            }),
            Handler::Italic => Some(Parsed::Mark {
                kind: "italic",
                content: self.parse_inline(tokens),
                attrs: None,
            }),
            Handler::Strike => Some(Parsed::Mark {
                kind: "strike",
                content: self.parse_inline(tokens),
                attrs: None,
            }),
            Handler::Code => Some(Parsed::Mark {
                kind: "code",
                content: vec![JNode::text(token.text.clone().unwrap_or_default())],
                attrs: None,
            }),
            Handler::Link => {
                let mut attrs = Map::new();
                attrs.insert("href".into(), opt_string(&token.href));
                let title = token.title.clone().filter(|t| !t.is_empty());
                attrs.insert("title".into(), opt_string(&title));
                Some(Parsed::Mark {
                    kind: "link",
                    content: self.parse_inline(tokens),
                    attrs: Some(attrs),
                })
            }
            Handler::Image => {
                let mut attrs = Map::new();
                attrs.insert("src".into(), opt_string(&token.href));
                attrs.insert("title".into(), opt_string(&token.title));
                attrs.insert("alt".into(), opt_string(&token.text));
                single(JNode::create("image", Some(attrs), None))
            }
            Handler::BlockImage => {
                let mut attrs = Map::new();
                attrs.insert("src".into(), opt_string(&token.href));
                attrs.insert("title".into(), opt_string(&token.title));
                attrs.insert("alt".into(), opt_string(&token.text));
                single(JNode::create("blockImage", Some(attrs), None))
            }
            Handler::Source(kind, key, trim) => {
                let mut attrs = Map::new();
                let source = if trim {
                    js_trim_end(&token.raw)
                } else {
                    &token.raw
                };
                attrs.insert(key.into(), Value::from(source));
                single(JNode::create(kind, Some(attrs), None))
            }
            Handler::MdxComponent => self.mdx_component(token),
        }
    }

    /// The list-item hook for marked's (bullet) lists.
    fn list_item(&mut self, token: &Token) -> Option<Parsed> {
        if token.kind != "list_item" {
            return Some(Parsed::Nodes(Vec::new()));
        }
        let tokens = token.tokens.as_deref().unwrap_or(&[]);
        let mut content: Vec<JNode> = Vec::new();
        if !tokens.is_empty() {
            if tokens.iter().any(|t| t.kind == "paragraph") {
                content = self.parse_tokens(tokens, true);
            } else {
                let first = &tokens[0];
                match &first.tokens {
                    Some(inline) if first.kind == "text" && !inline.is_empty() => {
                        let inline = self.parse_inline(inline);
                        content.push(JNode::create("paragraph", None, Some(inline)));
                        if tokens.len() > 1 {
                            let rest = self.parse_tokens(&tokens[1..], true);
                            content.extend(rest);
                        }
                    }
                    _ => content = self.parse_tokens(tokens, true),
                }
            }
        }
        expression_to_text(&mut content);
        // Something has to be there to type in, which an item starts with.
        // TypeScript makes text of a numbered list right after the bullet.
        if content
            .first()
            .is_none_or(|first| first.kind != "paragraph")
        {
            content.insert(0, JNode::create("paragraph", None, Some(Vec::new())));
        }
        single(JNode::create("listItem", task_attrs(token), Some(content)))
    }

    /// `parseListItems` from the ordered-list extension, which bypasses the
    /// list-item hook.
    fn parse_list_items(&mut self, items: &[Token]) -> Vec<JNode> {
        items
            .iter()
            .filter_map(|item| {
                if item.kind != "list_item" {
                    // `parseChildren([item])[0]`, which may be undefined;
                    // ProseMirror would then fail on the whole document.
                    return self
                        .parse_tokens(std::slice::from_ref(item), false)
                        .into_iter()
                        .next();
                }
                let mut content = Vec::new();
                for child in item.tokens.as_deref().unwrap_or(&[]) {
                    content.extend(self.parse_tokens(std::slice::from_ref(child), false));
                }
                expression_to_text(&mut content);
                if content.first().is_some_and(|node| node.kind != "paragraph") {
                    // An item starts with text, if only an empty line.
                    content.insert(0, JNode::create("paragraph", None, None));
                }
                Some(JNode::create("listItem", task_attrs(item), Some(content)))
            })
            .collect()
    }

    fn mdx_component(&mut self, token: &Token) -> Option<Parsed> {
        let data = token
            .custom
            .as_ref()
            .and_then(|c| c.downcast_ref::<MdxComponentData>())?;
        let mut slots = Vec::new();
        for slot in &data.slots {
            let mut children = Vec::new();
            for part in &slot.parts {
                match part {
                    SlotPart::Source(source) => {
                        let mut attrs = Map::new();
                        attrs.insert("source".into(), Value::from(source.as_str()));
                        children.push(JNode::create("mdxRawBlock", Some(attrs), None));
                    }
                    SlotPart::Tokens(index) => {
                        let tokens = token.nested.get(*index).map_or(&[][..], |t| &t[..]);
                        children.extend(self.parse_tokens(tokens, false));
                    }
                }
            }
            if children.is_empty() {
                children.push(JNode::create("paragraph", None, None));
            }
            let mut attrs = Map::new();
            attrs.insert("slot".into(), opt_string(&slot.name));
            slots.push(JNode::create("mdxSlot", Some(attrs), Some(children)));
        }
        let block = &data.block;
        let mut attrs = Map::new();
        attrs.insert("name".into(), Value::from(block.name.as_str()));
        let props = parse_props(&block.props_source).map_or(Value::Null, |props| {
            serde_json::to_value(props).unwrap_or(Value::Null)
        });
        attrs.insert("props".into(), props);
        attrs.insert(
            "propsSource".into(),
            Value::from(block.props_source.as_str()),
        );
        attrs.insert("raw".into(), Value::from(block.raw.as_str()));
        single(JNode::create("mdxComponent", Some(attrs), Some(slots)))
    }
}

/// The checkbox of a task. TypeScript leaves it out, and saving removed it.
fn task_attrs(item: &Token) -> Option<Map<String, Value>> {
    (item.task == Some(true)).then(|| {
        let checked = Value::from(item.checked == Some(true));
        Map::from_iter([("checked".to_string(), checked)])
    })
}

#[derive(Clone, Copy)]
enum Handler {
    Paragraph,
    Heading,
    Blockquote,
    BulletList,
    OrderedList,
    ListItem,
    CodeBlock,
    HorizontalRule,
    HardBreak,
    Text,
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Image,
    BlockImage,
    /// Atom nodes that keep their markdown verbatim: node type, attribute,
    /// and whether trailing white space is trimmed.
    Source(&'static str, &'static str, bool),
    MdxComponent,
}

/// The parse registry: handlers by token name, in registration order. The
/// MDX handlers are only reachable when their tokenizers ran.
fn handlers_for(kind: &str) -> &'static [Handler] {
    use Handler::*;
    match kind {
        "paragraph" => &[Paragraph],
        "heading" => &[Heading],
        "blockquote" => &[Blockquote],
        "list" => &[BulletList, OrderedList],
        "list_item" => &[ListItem],
        "code" => &[CodeBlock],
        "hr" => &[HorizontalRule],
        "br" => &[HardBreak],
        "text" => &[Text],
        "strong" => &[Bold],
        "em" => &[Italic],
        "del" => &[Strike],
        "codespan" => &[Code],
        "link" => &[Link],
        "image" => &[Image],
        "blockImage" => &[BlockImage],
        "htmlBlock" => &[Source("htmlBlock", "source", true)],
        "htmlInline" => &[Source("htmlInline", "source", false)],
        // Differs from the TypeScript, which has no handler for tables and so
        // dropped them.
        "table" | "footnote" => &[Source("markdownBlock", "source", true)],
        "mdxImport" => &[Source("mdxImport", "statement", true)],
        "mdxRawBlock" | "templateBlock" => &[Source("mdxRawBlock", "source", true)],
        "mdxRawInline" | "template" => &[Source("mdxRawInline", "source", false)],
        "mdxComponent" => &[MdxComponent],
        _ => &[],
    }
}

/// `getHandlerForToken` for inline tokens: the first parse handler. (Its
/// fallback to render handlers by node name finds nothing more here.)
fn inline_handler_for(kind: &str) -> Option<Handler> {
    handlers_for(kind).first().copied()
}

/// Inline HTML split across tokens (`<em>`, text, `</em>`) is merged back
/// into one fragment: returns it and the index of the closing token.
fn merge_split_html(tokens: &[Token], i: usize) -> Option<(String, usize)> {
    let token = &tokens[i];
    let raw = token_html(token);
    let closing = js_re!(r"^<\/[\s]*[\w-]+");
    if closing.is_match(&raw) || raw.ends_with("/>") {
        return None;
    }
    let open = js_re!(r"^<[\s]*([\w-]+)(\s|>|\/|$)").captures(&raw)?;
    let name = open.get(1)?.as_str();
    let mut parts = vec![raw.clone()];
    for (j, next) in tokens.iter().enumerate().skip(i + 1) {
        let next_raw = token_html(next);
        parts.push(next_raw.clone());
        if next.kind == "html" && closes_tag(&next_raw, name) {
            return Some((parts.concat(), j));
        }
    }
    None
}

fn token_html(token: &Token) -> String {
    // `(token.raw ?? token.text ?? '')`: raw is always present.
    token.raw.clone()
}

/// `new RegExp(`^<\/\s*${name}\b`, 'i')`.
fn closes_tag(raw: &str, name: &str) -> bool {
    let Some(rest) = raw.strip_prefix("</") else {
        return false;
    };
    let rest = rest.trim_start_matches(super::js::is_js_space);
    if rest.len() < name.len() || !rest.is_char_boundary(name.len()) {
        return false;
    }
    let (head, tail) = rest.split_at(name.len());
    if !head.eq_ignore_ascii_case(name) {
        return false;
    }
    // `\b`: a word/non-word change between the name's end and what follows.
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let last_is_word = head.bytes().last().is_some_and(word);
    let next_is_word = tail.bytes().next().is_some_and(word);
    last_is_word != next_is_word
}

/// HTML that isn't a whole element, or not one Posto can read, and comments.
/// They keep their source. TypeScript drops what the document has no nodes for.
fn parse_html(token: &Token) -> Option<Vec<JNode>> {
    if js_re!(r"(?i)^<br\s*/?>$").is_match(token.raw.trim()) {
        return parse_html_token(token);
    }
    let (kind, source) = match token.block {
        Some(true) => ("htmlBlock", js_trim_end(&token.raw)),
        _ => ("htmlInline", token.raw.as_str()),
    };
    let mut attrs = Map::new();
    attrs.insert("source".into(), Value::from(source));
    Some(vec![JNode::create(kind, Some(attrs), None)])
}

fn source_of(node: &JNode) -> Option<&str> {
    let raw = matches!(node.kind.as_str(), "mdxRawBlock" | "mdxRawInline");
    node.attrs.as_ref().filter(|_| raw)?.get("source")?.as_str()
}

/// `applyMarkToContent`: the mark goes on text nodes, and recursively into
/// other nodes' content. It also goes on images and other inline atoms, which
/// TypeScript leaves out, so a linked image lost its link there.
fn apply_mark(kind: &str, content: Vec<JNode>, attrs: Option<&Map<String, Value>>) -> Vec<JNode> {
    content
        .into_iter()
        .map(|mut node| {
            let inline = matches!(
                node.kind.as_str(),
                "text" | "image" | "htmlInline" | "mdxRawInline"
            );
            if inline {
                node.marks.push(JMark {
                    kind: kind.to_string(),
                    attrs: attrs.cloned(),
                });
            } else {
                node.content = node.content.map(|c| apply_mark(kind, c, attrs));
            }
            node
        })
        .collect()
}

fn marks_equal(a: &[JMark], b: &[JMark]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut consumed = vec![false; b.len()];
    a.iter().all(|mark| {
        let found = b.iter().enumerate().position(|(i, other)| {
            !consumed[i]
                && other.kind == mark.kind
                && attrs_equal(other.attrs.as_ref(), mark.attrs.as_ref())
        });
        match found {
            Some(i) => {
                consumed[i] = true;
                true
            }
            None => false,
        }
    })
}

/// TipTap's `attrsEqual`: same keys, `Object.is` values.
pub(crate) fn attrs_equal(a: Option<&Map<String, Value>>, b: Option<&Map<String, Value>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k) == Some(v)),
        _ => false,
    }
}

/// Puts the expression a list item starts with in a paragraph, as an item
/// can't start with a block.
fn expression_to_text(content: &mut [JNode]) {
    let Some(first) = content.first_mut().filter(|n| n.kind == "mdxRawBlock") else {
        return;
    };
    let Some(source) = source_of(first).map(str::to_string) else {
        return;
    };
    let text = if is_template(&source) {
        let mut inline = first.clone();
        inline.kind = "mdxRawInline".into();
        inline
    } else if source.starts_with('{') {
        JNode::text(source)
    } else {
        return;
    };
    *first = JNode::create("paragraph", None, Some(vec![text]));
}
