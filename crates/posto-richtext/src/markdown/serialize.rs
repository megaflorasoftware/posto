//! The document to markdown: `MarkdownManager.serialize` from
//! `@tiptap/markdown`, with the `renderMarkdown` hooks of the extensions the
//! desktop editor registers. It renders what `editor.getJSON()` holds, so
//! empty content and empty mark lists count as absent, as in that JSON.

use super::braces;
use super::escape::{destination, escape};
use super::extensions;
use super::js::{is_js_space, js_re, js_trim};
use super::parse::attrs_equal;
use super::sources::{has_wrapped_source, Sources, Write};
use super::templates::{self, is_template};
use super::{BodySyntax, Style};
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use posto_core::mdx::{scan_any_element, serialize_jsx, slot_attr, MdxProp};
use posto_core::shortcodes::{write_shortcode, TagForm};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::Arc;

const EMPTY_PARAGRAPH_MARKDOWN: &str = "&nbsp;";

pub(crate) fn serialize_doc(doc: &Node, syntax: &BodySyntax, style: &Style) -> String {
    let result = render(
        doc,
        Rendering {
            syntax,
            style,
            marker: None,
        },
    );
    if is_empty_output(&result) {
        String::new()
    } else {
        result
    }
}

/// How [`render`] is to write blocks.
#[derive(Clone, Copy)]
pub(super) struct Rendering<'a> {
    pub syntax: &'a BodySyntax,
    pub style: &'a Style,
    /// The marker of a list that the blocks start with.
    pub marker: Option<char>,
}

pub(super) fn render(node: &Node, rendering: Rendering) -> String {
    let Rendering {
        syntax,
        style,
        marker,
    } = rendering;
    let renderer = Renderer {
        syntax,
        first: marker,
        marker: '-',
    };
    let mut sources = Sources::default();
    let length = |text: &str| match syntax.is_mdx() {
        true => braces::source_length(text),
        false => templates::template_length(text, syntax.templates),
    };
    let atom = |node: &Node| renderer.node(node, None, 0, 0);
    let address = |node: &Node, next: Option<&Node>| address(node, next, syntax, style);
    let write = Write {
        length: &length,
        atom: &atom,
        address: &address,
    };
    let masked = sources.mask(node, &write);
    let node = masked.as_ref().unwrap_or(node);
    let masked = style.entities.mask(node);
    let node = masked.as_ref().unwrap_or(node);
    let escaped = escape(node, None, syntax.is_mdx(), style);
    let node = escaped.as_ref().unwrap_or(node);
    let result = renderer.node(node, None, 0, 0);
    sources.unmask(style.entities.unmask(result))
}

/// The source that `node` is in a template that's kept as it is: its text without
/// any escapes.
pub(crate) fn verbatim(node: &Node, syntax: &BodySyntax) -> String {
    let renderer = Renderer {
        syntax,
        first: None,
        marker: '-',
    };
    renderer.node(node, None, 0, 0)
}

/// The Markdown for a link whose text is its address, when that can do without
/// saying it twice. `next` is what's after it.
fn address(node: &Node, next: Option<&Node>, syntax: &BodySyntax, style: &Style) -> Option<String> {
    let link = node.marks.iter().find(|mark| mark.kind == MarkKind::Link)?;
    let text = node.text.as_deref()?;
    let href = attr_string(&link.attrs, "href");
    if !attr_string(&link.attrs, "title").is_empty() {
        return None;
    }
    let is_mail = href.strip_prefix("mailto:") == Some(text);
    let is_page = href == text && js_re!(r"^[a-zA-Z][a-zA-Z0-9+.-]{1,31}:").is_match(text);
    let is_short = text.starts_with("www.") && href.strip_prefix("http://") == Some(text);
    if !(is_mail || is_page || is_short) || text.contains(['<', '>']) || text.contains(is_js_space)
    {
        return None;
    }
    // MDX takes the brackets for a component.
    if !syntax.is_mdx() && !is_short && !style.bare_addresses {
        return Some(format!("<{text}>"));
    }
    let after = next.and_then(|next| next.text.as_deref()).unwrap_or("");
    let line = format!("{text}{after}");
    let tokens = extensions::lexer(syntax).inline_tokens(&line);
    let first = tokens.first()?;
    (first.kind == "link" && first.raw == text).then(|| text.to_string())
}

/// Only white space, `&nbsp;` and NBSPs: an empty document.
fn is_empty_output(markdown: &str) -> bool {
    js_trim(
        &markdown
            .replace(EMPTY_PARAGRAPH_MARKDOWN, "")
            .replace('\u{a0}', ""),
    )
    .is_empty()
}

fn is_indenting(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::BulletList | NodeKind::OrderedList)
}

/// `String(value)` for attribute values.
pub(crate) fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), js_number_string),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `attrs.key ?? ""`, as text.
fn attr_string(attrs: &Attrs, key: &str) -> String {
    match attrs.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(value) => js_string(value),
    }
}

/// `String(number)` in JavaScript.
pub(crate) fn js_number_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    let formatted = format!("{:e}", n.abs());
    let (mantissa, exponent) = formatted.split_once('e').unwrap_or((&formatted, "0"));
    let digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let k = digits.len() as i32;
    let point = exponent + 1;
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        let (int, frac) = digits.split_at(point as usize);
        format!("{int}.{frac}")
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let e = point - 1;
        let e_sign = if e < 0 { "-" } else { "+" };
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{e_sign}{}", e.abs())
        } else {
            format!("{first}.{rest}e{e_sign}{}", e.abs())
        }
    };
    format!("{sign}{body}")
}

/// Inline code, with more backticks around it than are in it.
pub(super) fn code_span(code: &str) -> String {
    let runs = code.split(|ch| ch != '`').map(str::len);
    let ticks = "`".repeat(runs.max().unwrap_or(0) + 1);
    let spaced = code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty();
    match spaced || code.starts_with('`') || code.ends_with('`') {
        true => format!("{ticks} {code} {ticks}"),
        false => format!("{ticks}{code}{ticks}"),
    }
}

/// How many backticks go around code: more than it has at the start of a line.
fn fence_length(code: &str) -> usize {
    let runs = code.lines().map(|line| {
        let line = line.trim_start();
        line.len() - line.trim_start_matches('`').len()
    });
    runs.max().map_or(3, |longest| (longest + 1).max(3))
}

/// Whether `node` is a template tag, which isn't there any more when Markdown
/// is read.
fn is_tag(node: &Node) -> bool {
    node.kind == NodeKind::RawBlock && is_template(&attr_string(&node.attrs, "source"))
}

pub(super) fn is_empty_paragraph(node: &Node) -> bool {
    node.kind == NodeKind::Paragraph && node.content.is_empty()
}

fn goes_beside_marker(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CodeBlock
            | NodeKind::Heading
            | NodeKind::Blockquote
            | NodeKind::BulletList
            | NodeKind::OrderedList
            | NodeKind::HorizontalRule
            | NodeKind::HtmlBlock
            | NodeKind::BlockImage
            | NodeKind::MarkdownBlock
            | NodeKind::MdxComponent
    )
}

/// Whether `node` would read as part of `previous` on the line below it in a
/// list item. The TypeScript only puts a blank line before paragraphs.
fn needs_blank_line(previous: &Node, node: &Node) -> bool {
    match node.kind {
        NodeKind::Paragraph
        | NodeKind::HorizontalRule
        | NodeKind::MarkdownBlock
        | NodeKind::BlockImage
        | NodeKind::HtmlBlock
        | NodeKind::MdxComponent
        | NodeKind::RawBlock => !is_tag(previous) && !is_tag(node),
        NodeKind::Blockquote if previous.kind == NodeKind::Blockquote => true,
        NodeKind::Blockquote | NodeKind::BulletList | NodeKind::OrderedList
            if starts_with_late_number(node) =>
        {
            true
        }
        _ => previous.kind == NodeKind::HtmlBlock,
    }
}

/// Whether the first line of `node` has a list that doesn't start at 1, which
/// can't directly follow text. Astro's parser has this rule even for one
/// inside of a quote or another list.
fn starts_with_late_number(node: &Node) -> bool {
    match node.kind {
        NodeKind::OrderedList if list_start(node) != 1 => true,
        NodeKind::Blockquote | NodeKind::BulletList | NodeKind::OrderedList => {
            let item = node
                .content
                .first()
                .filter(|_| node.kind != NodeKind::Blockquote);
            let content = item.map_or(&node.content, |item| &item.content);
            // The empty text of an item isn't in the file.
            let first = content
                .iter()
                .find(|node| node.kind != NodeKind::Paragraph || !node.content.is_empty());
            first.is_some_and(|first| starts_with_late_number(first))
        }
        _ => false,
    }
}

fn list_start(list: &Node) -> i64 {
    let start = list.attrs.get("start").and_then(Value::as_f64);
    start.map_or(1, |start| start as i64)
}

/// Another marker for a list, so that it doesn't go on in the one next to it.
pub(super) fn other_marker(kind: NodeKind, avoid: &[char]) -> char {
    let markers = match kind {
        NodeKind::OrderedList => &['.', ')'][..],
        _ => &['-', '*', '+'],
    };
    let free = markers.iter().find(|marker| !avoid.contains(marker));
    *free.unwrap_or(&markers[0])
}

/// Marks keyed by type in insertion order, like a JavaScript `Map`.
#[derive(Clone, Default)]
struct MarkMap(Vec<(MarkKind, Mark)>);

impl MarkMap {
    fn from_marks(marks: &[Mark]) -> Self {
        let mut map = MarkMap::default();
        for mark in marks {
            map.set(mark.clone());
        }
        map
    }
    fn get(&self, kind: MarkKind) -> Option<&Mark> {
        self.0.iter().find(|(k, _)| *k == kind).map(|(_, m)| m)
    }
    fn has(&self, kind: MarkKind) -> bool {
        self.get(kind).is_some()
    }
    fn set(&mut self, mark: Mark) {
        match self.0.iter_mut().find(|(k, _)| *k == mark.kind) {
            Some(entry) => entry.1 = mark,
            None => self.0.push((mark.kind, mark)),
        }
    }
    fn delete(&mut self, kind: MarkKind) {
        self.0.retain(|(k, _)| *k != kind);
    }
    fn keys(&self) -> Vec<MarkKind> {
        self.0.iter().map(|(k, _)| *k).collect()
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Opening {
    Markdown,
    Html,
}

/// Which way each open mark was opened.
#[derive(Default)]
struct Modes(Vec<(MarkKind, Opening)>);

impl Modes {
    fn get(&self, kind: MarkKind) -> Opening {
        self.0
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(Opening::Markdown, |(_, m)| *m)
    }
    fn set(&mut self, kind: MarkKind, mode: Opening) {
        match self.0.iter_mut().find(|(k, _)| *k == kind) {
            Some(entry) => entry.1 = mode,
            None => self.0.push((kind, mode)),
        }
    }
    fn delete(&mut self, kind: MarkKind) {
        self.0.retain(|(k, _)| *k != kind);
    }
}

/// Mark attributes as `getJSON` shows them: absent when there are none.
fn mark_attrs(mark: &Mark) -> Option<&Map<String, Value>> {
    (!mark.attrs.is_empty()).then_some(&mark.attrs)
}

fn same_mark(a: &Mark, b: &Mark) -> bool {
    a.kind == b.kind && attrs_equal(mark_attrs(a), mark_attrs(b))
}

fn html_reopen(kind: MarkKind) -> Option<(&'static str, &'static str)> {
    match kind {
        MarkKind::Bold => Some(("<strong>", "</strong>")),
        MarkKind::Italic => Some(("<em>", "</em>")),
        _ => None,
    }
}

fn mark_opening(mark: &Mark, mode: Opening) -> String {
    if mode == Opening::Html {
        return html_reopen(mark.kind).map_or(String::new(), |(open, _)| open.into());
    }
    match mark.kind {
        MarkKind::Bold => "**",
        MarkKind::Italic => "*",
        MarkKind::Strike => "~~",
        MarkKind::Code => "`",
        MarkKind::Link => "[",
    }
    .into()
}

fn next_has(next: Option<&Node>, mark: &Mark) -> bool {
    next.is_some_and(|n| n.marks.iter().any(|m| same_mark(m, mark)))
}

/// `getMarksToOpenForSerialization`: marks ending on this node first
/// (innermost), then continuing ones, each group with higher ranks inside.
fn marks_to_open(active: &MarkMap, current: &MarkMap, next: Option<&Node>) -> Vec<Mark> {
    let opening: Vec<Mark> = current
        .0
        .iter()
        .filter(|(kind, mark)| match active.get(*kind) {
            Some(open) => !attrs_equal(mark_attrs(open), mark_attrs(mark)),
            None => true,
        })
        .map(|(_, mark)| mark.clone())
        .collect();
    if opening.len() <= 1 {
        return opening;
    }
    let (mut ending, mut continuing): (Vec<Mark>, Vec<Mark>) =
        opening.into_iter().partition(|m| !next_has(next, m));
    ending.sort_by_key(|m| std::cmp::Reverse(m.kind));
    continuing.sort_by_key(|m| std::cmp::Reverse(m.kind));
    ending.extend(continuing);
    ending
}

/// `findMarksToClose`.
fn marks_to_close(current: &MarkMap, next: Option<&Node>) -> Vec<MarkKind> {
    current
        .0
        .iter()
        .filter(|(_, mark)| !next_has(next, mark))
        .map(|(kind, _)| *kind)
        .collect()
}

fn mark_sets_equal(a: &MarkMap, b: &MarkMap) -> bool {
    a.len() == b.len()
        && a.0.iter().all(|(kind, mark)| {
            b.get(*kind)
                .is_some_and(|other| attrs_equal(mark_attrs(mark), mark_attrs(other)))
        })
}

/// `findMarksToCloseAtEnd`.
fn marks_to_close_at_end(
    active: &MarkMap,
    current: &MarkMap,
    next: Option<&Node>,
) -> Vec<MarkKind> {
    let all_reversed = || active.keys().into_iter().rev().collect();
    let Some(next) = next else {
        return all_reversed();
    };
    if next.marks.is_empty() {
        return all_reversed();
    }
    if mark_sets_equal(current, &MarkMap::from_marks(&next.marks)) {
        return Vec::new();
    }
    active
        .0
        .iter()
        .rev()
        .filter(|(_, mark)| !next_has(Some(next), mark))
        .map(|(kind, _)| *kind)
        .collect()
}

/// Splits trailing `\s+` (JavaScript white space) off `text`.
fn split_trailing_space(text: &mut String) -> String {
    match js_re!(r"\s+$").find(text).map(|m| m.start()) {
        Some(start) => text.split_off(start),
        None => String::new(),
    }
}

/// Splits leading `\s+` off `text`.
fn split_leading_space(text: &mut String) -> String {
    match js_re!(r"^\s+").find(text).map(|m| m.end()) {
        Some(end) => {
            let rest = text.split_off(end);
            std::mem::replace(text, rest)
        }
        None => String::new(),
    }
}

/// A link's or image's title.
fn quoted(title: &str) -> String {
    let escaped =
        js_re!(r#"\\.|""#).replace_all(title, |found: &regex::Captures| match &found[0] {
            "\"" => "\\\"".to_string(),
            pair => pair.to_string(),
        });
    format!("\"{escaped}\"")
}

/// An image's description. It's kept as its Markdown, so only a bracket that
/// would end it is escaped.
fn alternative(alt: &str) -> String {
    let mut depth = 0i32;
    let mut balanced = true;
    for ch in alt.chars() {
        depth += i32::from(ch == '[') - i32::from(ch == ']');
        balanced &= (0..=1).contains(&depth);
    }
    match balanced && depth == 0 {
        true => alt.to_string(),
        false => js_re!(r"\\?([\[\]])").replace_all(alt, r"\$1").into_owned(),
    }
}

#[derive(Clone, Copy)]
struct Renderer<'a> {
    syntax: &'a BodySyntax,
    /// See [`Rendering::marker`].
    first: Option<char>,
    /// The marker of the list whose items are written.
    marker: char,
}

impl Renderer<'_> {
    /// The marker for a list, which another right above it can't have.
    fn list_marker(&self, list: &Node, parent: Option<&Node>, index: usize) -> char {
        let blocks = parent.map_or(&[][..], |parent| &parent.content[..index]);
        let shown = blocks
            .iter()
            .rev()
            .filter(|block| !is_empty_paragraph(block));
        let above = shown
            .clone()
            .take_while(|block| block.kind == list.kind)
            .count();
        let starts = above == shown.count() && parent.is_some_and(|p| p.kind == NodeKind::Doc);
        let numbered = list.kind == NodeKind::OrderedList;
        let fits = |marker: &char| matches!(marker, '.' | ')') == numbered;
        let first = self.first.filter(fits).filter(|_| starts);
        let first = first.unwrap_or_else(|| other_marker(list.kind, &[]));
        match above % 2 {
            0 => first,
            _ => other_marker(list.kind, &[first]),
        }
    }

    /// `renderNodeToMarkdown(node, parentNode, index, level)`.
    fn node(&self, node: &Node, parent: Option<&Node>, index: usize, level: usize) -> String {
        if node.kind == NodeKind::Text {
            return node.text_str().to_string();
        }
        let previous = parent
            .filter(|_| index > 0)
            .and_then(|p| p.content.get(index - 1))
            .map(Arc::as_ref);
        let child_level = if is_indenting(node.kind) {
            level + 1
        } else {
            level
        };
        let children = |nodes: &[Arc<Node>], separator: &str| {
            self.nodes(nodes, Some(node), separator, child_level)
        };
        let child = |c: &Node, i: usize| self.node(c, Some(node), i, child_level);
        let attrs = &node.attrs;
        match node.kind {
            NodeKind::Doc => children(&node.content, "\n\n"),
            NodeKind::Paragraph => {
                if node.content.is_empty() {
                    // The second and later empty paragraphs in a run emit
                    // `&nbsp;` so the blank lines survive a reload.
                    let previous_empty = previous
                        .is_some_and(|p| p.kind == NodeKind::Paragraph && p.content.is_empty());
                    return if previous_empty {
                        EMPTY_PARAGRAPH_MARKDOWN.into()
                    } else {
                        String::new()
                    };
                }
                // Space at its start isn't part of a text, and makes code of it
                // or puts it in the list above.
                let text = children(&node.content, "");
                text.trim_start_matches(' ').to_string()
            }
            NodeKind::Heading => {
                if node.content.is_empty() {
                    return String::new();
                }
                let level = attrs.get("level").and_then(Value::as_f64).unwrap_or(1.0);
                let level = if level >= 1.0 { level as usize } else { 1 };
                // Underlined headings can have several lines.
                let text = children(&node.content, "").replace('\n', " ");
                format!("{} {text}", "#".repeat(level))
            }
            NodeKind::Blockquote => {
                if node.content.is_empty() {
                    return String::new();
                }
                let parts: Vec<String> = node
                    .content
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        child(c, i)
                            .split('\n')
                            .map(|line| {
                                if js_trim(line).is_empty() {
                                    ">".to_string()
                                } else {
                                    format!("> {line}")
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .collect();
                parts.join("\n>\n")
            }
            NodeKind::BulletList | NodeKind::OrderedList => {
                if node.content.is_empty() {
                    return String::new();
                }
                let marker = self.list_marker(node, parent, index);
                let items = Renderer { marker, ..*self };
                items.nodes(&node.content, Some(node), "\n", child_level)
            }
            NodeKind::ListItem => {
                let block_first = matches!(&node.content[..], [text, block, ..]
                    if is_empty_paragraph(text) && goes_beside_marker(block.kind));
                // The text an item needs in the editor isn't there in the file.
                let content = &node.content[usize::from(block_first)..];
                let Some((first, rest)) = content.split_first() else {
                    return String::new();
                };
                let prefix = match parent.filter(|list| list.kind == NodeKind::OrderedList) {
                    Some(list) => format!("{}{} ", list_start(list) + index as i64, self.marker),
                    None => format!("{} ", self.marker),
                };
                let mut main = children(std::slice::from_ref(first), "");
                // Only what lines up with the item's text belongs to it. Differs
                // from the TypeScript, which always used two spaces: too few
                // under a number.
                let indent = " ".repeat(prefix.len());
                // Lines of text continue the item wherever they start. Lines of
                // code or HTML would end it.
                let only_text = first.kind == NodeKind::Paragraph
                    && !first.content.iter().any(|node| {
                        matches!(node.kind, NodeKind::HtmlInline | NodeKind::RawInline)
                    });
                if !only_text || has_wrapped_source(&main) {
                    main = main
                        .replace('\n', &format!("\n{indent}"))
                        .replace(&format!("\n{indent}\n"), "\n\n");
                }
                // Without text, the brackets would read as text.
                let checkbox = match node.attrs.get("checked") {
                    Some(Value::Bool(_)) if main.is_empty() || block_first => "",
                    Some(Value::Bool(true)) => "[x] ",
                    Some(Value::Bool(false)) => "[ ] ",
                    _ => "",
                };
                let mut output = format!("{prefix}{checkbox}{main}");
                let mut previous = first;
                for (i, item) in rest.iter().enumerate() {
                    let indented = child(item, i + 1)
                        .split('\n')
                        .map(|line| match line {
                            "" if item.kind != NodeKind::Paragraph => String::new(),
                            _ => format!("{indent}{line}"),
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    output.push_str(if needs_blank_line(previous, item) {
                        "\n\n"
                    } else {
                        "\n"
                    });
                    output.push_str(&indented);
                    previous = item;
                }
                output
            }
            NodeKind::CodeBlock => {
                let language = match attrs.get("language") {
                    None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => js_string(other),
                };
                let code = children(&node.content, "");
                let fence = "`".repeat(fence_length(&code));
                format!("{fence}{language}\n{code}\n{fence}")
            }
            NodeKind::HorizontalRule => "---".into(),
            NodeKind::HardBreak => "  \n".into(),
            NodeKind::Image | NodeKind::BlockImage => {
                let src = attr_string(attrs, "src");
                let src = destination(&src, self.syntax.templates);
                let alt = alternative(&attr_string(attrs, "alt"));
                let title = attr_string(attrs, "title");
                if title.is_empty() {
                    format!("![{alt}]({src})")
                } else {
                    format!("![{alt}]({src} {})", quoted(&title))
                }
            }
            NodeKind::HtmlBlock
            | NodeKind::HtmlInline
            | NodeKind::MarkdownBlock
            | NodeKind::RawBlock
            | NodeKind::RawInline => attr_string(attrs, "source"),
            NodeKind::MdxImport => attr_string(attrs, "statement"),
            NodeKind::MdxSlot => children(&node.content, "\n\n"),
            NodeKind::MdxComponent => self.component(node, child_level),
            NodeKind::Text => String::new(),
        }
    }

    fn component(&self, node: &Node, child_level: usize) -> String {
        let attrs = &node.attrs;
        if let Some(Value::String(raw)) = attrs.get("raw") {
            return raw.clone();
        }
        let mut parts: Vec<String> = Vec::new();
        for slot in &node.content {
            if slot.kind != NodeKind::MdxSlot {
                continue;
            }
            // `renderChildren(slot.content, "\n\n")`: rendered with the
            // component as their parent.
            let rendered = self.nodes(&slot.content, Some(node), "\n\n", child_level);
            let indent = source_indent(slot.content.first());
            let rendered = format!("{indent}{}", js_trim(&rendered));
            if is_empty_output(&rendered) {
                continue;
            }
            let Some(slot_name) = slot.attrs.get("slot").and_then(Value::as_str) else {
                parts.push(rendered);
                continue;
            };
            let keeps_own_slot = scan_any_element(&rendered).is_some_and(|el| {
                el.raw == rendered && slot_attr(&el.props_source).as_deref() == Some(slot_name)
            });
            if keeps_own_slot {
                parts.push(rendered);
            } else {
                parts.push(format!(
                    "<Fragment slot=\"{slot_name}\">\n{rendered}\n</Fragment>"
                ));
            }
        }
        let form = attrs
            .get("form")
            .and_then(|form| TagForm::deserialize(form).ok());
        // The template around these is filled in before the page's Markdown is
        // read, which takes text right below an HTML tag as part of it.
        let space = match form {
            Some(TagForm::Percent | TagForm::Tag) => "\n\n",
            _ => "\n",
        };
        let children = (!parts.is_empty()).then(|| format!("{space}{}{space}", parts.join("\n\n")));
        if let Some(form) = form.filter(|form| *form != TagForm::Jsx) {
            let verbatim = attrs.get("content").and_then(Value::as_str);
            let content = verbatim
                .map(str::to_string)
                .filter(|content| !content.is_empty());
            let props = attrs.get("props").filter(|props| !props.is_null());
            let props: Option<Vec<MdxProp>> =
                props.map(|props| Vec::deserialize(props).unwrap_or_default());
            return write_shortcode(
                &attr_string(attrs, "name"),
                form,
                props.as_deref(),
                &attr_string(attrs, "propsSource"),
                verbatim.is_some() || !node.content.is_empty(),
                content.or(children).as_deref(),
            );
        }
        let name = attrs
            .get("name")
            .map_or_else(|| "undefined".into(), js_string);
        match attrs.get("props") {
            Some(Value::Null) => {
                // Unparseable props: reassemble around the original tag source.
                let props_source = attrs
                    .get("propsSource")
                    .map_or_else(|| "undefined".into(), js_string);
                match children {
                    None => format!("<{name}{props_source}/>"),
                    Some(children) => format!("<{name}{props_source}>{children}</{name}>"),
                }
            }
            props => {
                let props: Vec<MdxProp> = props
                    .and_then(|p| serde_json::from_value(p.clone()).ok())
                    .unwrap_or_default();
                serialize_jsx(&name, &props, children.as_deref())
            }
        }
    }

    /// `renderNodesWithMarkBoundaries`.
    fn nodes(
        &self,
        nodes: &[Arc<Node>],
        parent: Option<&Node>,
        separator: &str,
        level: usize,
    ) -> String {
        let mut result: Vec<String> = Vec::with_capacity(nodes.len());
        let mut active = MarkMap::default();
        let mut reopen_with_html: Vec<MarkKind> = Vec::new();
        let mut modes = Modes::default();

        for (i, node) in nodes.iter().enumerate() {
            let next = nodes.get(i + 1).map(Arc::as_ref);
            if node.kind != NodeKind::Text {
                // Close every open mark around the node and reopen the ones the
                // node itself carries (never after a hard break).
                let mut reopen: Vec<(Mark, Opening)> = Vec::new();
                for (kind, mark) in &active.0 {
                    if node.marks.iter().any(|m| m.kind == *kind) {
                        reopen.push((mark.clone(), modes.get(*kind)));
                    }
                }
                let mut before = String::new();
                for (kind, mark) in active.0.iter().rev() {
                    before = self.mark_closing(mark, modes.get(*kind)) + &before;
                }
                active = MarkMap::default();
                modes = Modes::default();
                let content = self.node(node, parent, i, level);
                let mut after = String::new();
                if node.kind != NodeKind::HardBreak {
                    for (mark, mode) in reopen {
                        modes.set(mark.kind, mode);
                        after.push_str(&mark_opening(&mark, mode));
                        active.set(mark);
                    }
                }
                result.push(before + &content + &after);
                continue;
            }

            let mut text = node.text_str().to_string();
            let current = MarkMap::from_marks(&node.marks);
            let opening = marks_to_open(&active, &current, next);
            let closing = marks_to_close(&current, next);
            let closing_here: Vec<MarkKind> =
                closing.iter().copied().filter(|k| active.has(*k)).collect();
            let crossed = !closing_here.is_empty() && !opening.is_empty();

            let mut middle_trailing = String::new();
            if !closing.is_empty() && !crossed {
                middle_trailing = split_trailing_space(&mut text);
            }
            if !crossed {
                for kind in closing.iter().rev() {
                    if !active.has(*kind) {
                        continue;
                    }
                    if let Some(mark) = current.get(*kind) {
                        text.push_str(&self.mark_closing(mark, modes.get(*kind)));
                    }
                    active.delete(*kind);
                    modes.delete(*kind);
                }
            }

            let mut leading = String::new();
            if !opening.is_empty() {
                leading = split_leading_space(&mut text);
            }
            for mark in &opening {
                let mode = if reopen_with_html.contains(&mark.kind) {
                    Opening::Html
                } else {
                    Opening::Markdown
                };
                text = mark_opening(mark, mode) + &text;
                modes.set(mark.kind, mode);
                reopen_with_html.retain(|k| *k != mark.kind);
            }
            if !crossed {
                for mark in opening.iter().rev() {
                    active.set(mark.clone());
                }
            }
            text = leading + &text;

            let closing_at_end: Vec<MarkKind> = if crossed {
                for mark in &opening {
                    let continues =
                        next.is_some_and(|n| n.marks.iter().any(|m| m.kind == mark.kind));
                    if continues
                        && html_reopen(mark.kind).is_some()
                        && !reopen_with_html.contains(&mark.kind)
                    {
                        reopen_with_html.push(mark.kind);
                    }
                }
                let order = active.keys();
                let position =
                    |k: &MarkKind| order.iter().position(|o| o == k).map_or(-1, |p| p as i64);
                let mut lifo = closing_here.clone();
                lifo.sort_by_key(|k| std::cmp::Reverse(position(k)));
                opening.iter().map(|m| m.kind).chain(lifo).collect()
            } else {
                marks_to_close_at_end(&active, &current, next)
            };

            let mut trailing = String::new();
            if !closing_at_end.is_empty() {
                trailing = split_trailing_space(&mut text);
            }
            for kind in &closing_at_end {
                if let Some(mark) = active.get(*kind).or_else(|| current.get(*kind)) {
                    text.push_str(&self.mark_closing(mark, modes.get(*kind)));
                }
                active.delete(*kind);
                modes.delete(*kind);
            }
            text.push_str(&trailing);
            text.push_str(&middle_trailing);
            result.push(text);
        }
        result.join(separator)
    }
    fn mark_closing(&self, mark: &Mark, mode: Opening) -> String {
        if mode == Opening::Html {
            return html_reopen(mark.kind).map_or(String::new(), |(_, close)| close.into());
        }
        match mark.kind {
            MarkKind::Bold => "**".into(),
            MarkKind::Italic => "*".into(),
            MarkKind::Strike => "~~".into(),
            MarkKind::Code => "`".into(),
            MarkKind::Link => {
                let href = destination(&attr_string(&mark.attrs, "href"), self.syntax.templates);
                let title = attr_string(&mark.attrs, "title");
                if title.is_empty() {
                    format!("]({href})")
                } else {
                    format!("]({href} {})", quoted(&title))
                }
            }
        }
    }
}

/// The indentation of a component that's written as its source, which is part
/// of that.
fn source_indent(node: Option<&Arc<Node>>) -> &str {
    let source = node.filter(|node| node.kind == NodeKind::MdxComponent);
    let source = source.and_then(|node| node.attrs.get("raw")?.as_str());
    let source = source.unwrap_or_default();
    &source[..source.len() - source.trim_start_matches([' ', '\t']).len()]
}
