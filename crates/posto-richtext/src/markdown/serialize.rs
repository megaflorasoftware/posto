//! The document to markdown: `MarkdownManager.serialize` from
//! `@tiptap/markdown`, with the `renderMarkdown` hooks of the extensions the
//! desktop editor registers. It renders what `editor.getJSON()` holds, so
//! empty content and empty mark lists count as absent, as in that JSON.

use super::braces::{has_wrapped_source, Sources};
use super::entities::{self, Entities};
use super::extensions::list_marker;
use super::js::{js_re, js_trim};
use super::parse::attrs_equal;
use super::BodySyntax;
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use posto_core::mdx::{scan_any_element, serialize_jsx, slot_attr, MdxProp};
use serde_json::{Map, Value};
use std::sync::Arc;

const EMPTY_PARAGRAPH_MARKDOWN: &str = "&nbsp;";

pub(crate) fn serialize_doc(doc: &Node, syntax: BodySyntax, entities: &Entities) -> String {
    let mut sources = Sources::default();
    let without_braces = if syntax.is_mdx() {
        sources.mask(doc)
    } else {
        None
    };
    let doc = without_braces.as_ref().unwrap_or(doc);
    let masked = entities.mask(doc);
    let result = entities.unmask(render_node(masked.as_ref().unwrap_or(doc), None, 0, 0));
    let result = sources.unmask(result);
    if is_empty_output(&result) {
        String::new()
    } else {
        result
    }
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

/// Text inside a code block or a code mark isn't escaped.
fn in_code(node: &Node, parent: Option<&Node>) -> bool {
    parent.is_some_and(|p| p.kind == NodeKind::CodeBlock)
        || node.marks.iter().any(|m| m.kind == MarkKind::Code)
}

fn encode_text(node: &Node, parent: Option<&Node>, line_start: Option<LineStart>) -> String {
    let mut line_start = line_start;
    let text = node.text.as_deref().unwrap_or("");
    if in_code(node, parent) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        if let Some(escape) = line_start.take().and_then(|at| line_start_escape(rest, at)) {
            out.push_str(&rest[..escape]);
            out.push('\\');
            out.push_str(&rest[escape..escape + 1]);
            rest = &rest[escape + 1..];
            continue;
        }
        // These are markdown the document holds as text.
        let source = match ch {
            '&' => entities::source_length(rest),
            '[' => footnote_length(rest),
            _ => None,
        };
        if let Some(length) = source {
            out.push_str(&rest[..length]);
            rest = &rest[length..];
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' => {
                line_start = Some(LineStart::Line);
                out.push(ch);
            }
            _ => out.push(ch),
        }
        rest = &rest[ch.len_utf8()..];
    }
    out
}

/// The length of the `[^label]` that `text` starts with. TypeScript escapes
/// its brackets, and the footnote no longer works.
fn footnote_length(text: &str) -> Option<usize> {
    let end = js_re!(r"^\[\^[^\s\[\]&<>\\`]+\]").find(text)?.end();
    (!text[end..].starts_with('(')).then_some(end)
}

#[derive(Clone, Copy, PartialEq)]
enum LineStart {
    /// The first line of a paragraph.
    Block,
    /// A later one, where less can interrupt it.
    Line,
}

/// Whether the text at `index` starts a line, with nothing before it there.
fn line_start(nodes: &[Arc<Node>], index: usize, parent: Option<&Node>) -> Option<LineStart> {
    let node = &nodes[index];
    if !node.marks.is_empty() {
        return None;
    }
    let Some(before) = index.checked_sub(1).map(|index| &nodes[index]) else {
        // `nodes` can be the part of the paragraph after a link.
        let first = parent.and_then(|parent| parent.content.first())?;
        return (Arc::ptr_eq(first, node) && parent?.kind == NodeKind::Paragraph)
            .then_some(LineStart::Block);
    };
    let breaks = before.kind == NodeKind::HardBreak
        || before
            .text
            .as_deref()
            .is_some_and(|text| text.ends_with('\n'));
    breaks.then_some(LineStart::Line)
}

/// Where a backslash goes in the line `text` starts, if it would otherwise
/// start a heading or list. TypeScript drops it.
fn line_start_escape(text: &str, at: LineStart) -> Option<usize> {
    let line = text.split('\n').next().unwrap_or("");
    let pattern = match at {
        LineStart::Block => {
            js_re!(r"^ {0,3}(?:(#{1,6}|[-+])(?:\s|$)|(-)[- ]*$|\d{1,9}([.)])(?:\s|$))")
        }
        LineStart::Line => js_re!(r"^ {0,3}(?:(#{1,6}|[-+])(?:\s|$)|([-=])[-= ]*$|1([.)])\s)"),
    };
    let caps = pattern.captures(line)?;
    let found = caps.get(1).or(caps.get(2)).or(caps.get(3))?;
    Some(found.start())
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

/// `renderNodeToMarkdown(node, parentNode, index, level)`.
fn render_node(node: &Node, parent: Option<&Node>, index: usize, level: usize) -> String {
    if node.kind == NodeKind::Text {
        return encode_text(node, parent, None);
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
        render_nodes(nodes, Some(node), separator, child_level)
    };
    let child = |c: &Node, i: usize| render_node(c, Some(node), i, child_level);
    let attrs = &node.attrs;
    match node.kind {
        NodeKind::Doc => children(&node.content, "\n\n"),
        NodeKind::Paragraph => {
            if node.content.is_empty() {
                // The second and later empty paragraphs in a run emit
                // `&nbsp;` so the blank lines survive a reload.
                let previous_empty =
                    previous.is_some_and(|p| p.kind == NodeKind::Paragraph && p.content.is_empty());
                return if previous_empty {
                    EMPTY_PARAGRAPH_MARKDOWN.into()
                } else {
                    String::new()
                };
            }
            children(&node.content, "")
        }
        NodeKind::Heading => {
            if node.content.is_empty() {
                return String::new();
            }
            let level = attrs.get("level").and_then(Value::as_f64).unwrap_or(1.0);
            let level = if level >= 1.0 { level as usize } else { 1 };
            format!("{} {}", "#".repeat(level), children(&node.content, ""))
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
            children(&node.content, "\n")
        }
        NodeKind::ListItem => {
            let numbered = parent.is_some_and(|list| list.kind == NodeKind::OrderedList);
            let block_first = matches!(&node.content[..], [text, block, ..]
                if text.kind == NodeKind::Paragraph
                    && text.content.is_empty()
                    && (block.kind == NodeKind::OrderedList
                        || numbered && goes_beside_marker(block.kind)));
            // The text an item needs in the editor isn't there in the file.
            let content = &node.content[usize::from(block_first)..];
            let Some((first, rest)) = content.split_first() else {
                return String::new();
            };
            let prefix = list_item_prefix(parent, index);
            let mut main = children(std::slice::from_ref(first), "");
            // Only what lines up with the item's text belongs to it. Differs
            // from the TypeScript, which always used two spaces: too few
            // under a number.
            let indent = " ".repeat(prefix.len());
            // Lines of text continue the item wherever they start. Lines of
            // code or HTML would end it.
            let only_text = first.kind == NodeKind::Paragraph
                && !first
                    .content
                    .iter()
                    .any(|node| matches!(node.kind, NodeKind::HtmlInline | NodeKind::MdxRawInline));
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
            if node.content.is_empty() {
                return format!("```{language}\n\n```");
            }
            format!("```{language}\n{}\n```", children(&node.content, ""))
        }
        NodeKind::HorizontalRule => "---".into(),
        NodeKind::HardBreak => "  \n".into(),
        NodeKind::Image | NodeKind::BlockImage => {
            let src = attr_string(attrs, "src");
            let alt = attr_string(attrs, "alt");
            let title = attr_string(attrs, "title");
            if title.is_empty() {
                format!("![{alt}]({src})")
            } else {
                format!("![{alt}]({src} \"{title}\")")
            }
        }
        NodeKind::HtmlBlock
        | NodeKind::HtmlInline
        | NodeKind::MarkdownBlock
        | NodeKind::MdxRawBlock
        | NodeKind::MdxRawInline => attr_string(attrs, "source"),
        NodeKind::MdxImport => attr_string(attrs, "statement"),
        NodeKind::MdxSlot => children(&node.content, "\n\n"),
        NodeKind::MdxComponent => render_component(node, child_level),
        NodeKind::Text => String::new(),
    }
}

fn goes_beside_marker(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CodeBlock
            | NodeKind::Heading
            | NodeKind::Blockquote
            | NodeKind::BulletList
            | NodeKind::OrderedList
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
        | NodeKind::MdxRawBlock => true,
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
        NodeKind::OrderedList if !list_item_prefix(Some(node), 0).starts_with("1.") => true,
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

fn list_item_prefix(parent: Option<&Node>, index: usize) -> String {
    let Some(list) = parent.filter(|p| p.kind == NodeKind::OrderedList) else {
        return "- ".into();
    };
    let start = list
        .attrs
        .get("start")
        .and_then(Value::as_f64)
        .filter(|&s| s != 0.0 && !s.is_nan())
        .unwrap_or(1.0);
    let kind = list
        .attrs
        .get("type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    list_marker(kind, start - 1.0 + index as f64)
}

fn render_component(node: &Node, child_level: usize) -> String {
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
        let rendered = render_nodes(&slot.content, Some(node), "\n\n", child_level);
        let rendered = js_trim(&rendered).to_string();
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
    let children = (!parts.is_empty()).then(|| format!("\n{}\n", parts.join("\n\n")));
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

fn mark_closing(mark: &Mark, mode: Opening) -> String {
    if mode == Opening::Html {
        return html_reopen(mark.kind).map_or(String::new(), |(_, close)| close.into());
    }
    match mark.kind {
        MarkKind::Bold => "**".into(),
        MarkKind::Italic => "*".into(),
        MarkKind::Strike => "~~".into(),
        MarkKind::Code => "`".into(),
        MarkKind::Link => {
            let href = attr_string(&mark.attrs, "href");
            let title = attr_string(&mark.attrs, "title");
            if title.is_empty() {
                format!("]({href})")
            } else {
                format!("]({href} \"{title}\")")
            }
        }
    }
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

fn link(node: &Node) -> Option<&Mark> {
    node.marks.iter().find(|mark| mark.kind == MarkKind::Link)
}

/// Links around images and other inline atoms. The TypeScript only writes
/// links around text, so here the nodes that share a link are written
/// without it and it goes around the result. Returns `None` when no link
/// holds anything but text.
fn render_linked_atoms(nodes: &[Arc<Node>], parent: Option<&Node>, level: usize) -> Option<String> {
    let same_link = |a: &Arc<Node>, b: &Arc<Node>| match (link(a), link(b)) {
        (Some(a), Some(b)) => same_mark(a, b),
        (None, None) => true,
        _ => false,
    };
    let holds_atom = |run: &[Arc<Node>]| {
        link(&run[0]).is_some() && run.iter().any(|node| node.kind != NodeKind::Text)
    };
    if !nodes.chunk_by(same_link).any(holds_atom) {
        return None;
    }
    let mut result = String::new();
    // Runs without such a link stay together, as marks can span them.
    let mut plain = 0;
    let mut at = 0;
    for run in nodes.chunk_by(same_link) {
        if holds_atom(run) {
            result.push_str(&render_nodes(&nodes[plain..at], parent, "", level));
            let inside: Vec<Arc<Node>> = run
                .iter()
                .map(|node| {
                    let mut node = Node::clone(node);
                    node.marks.retain(|mark| mark.kind != MarkKind::Link);
                    Arc::new(node)
                })
                .collect();
            let mark = link(&run[0])?;
            result.push_str(&mark_opening(mark, Opening::Markdown));
            result.push_str(&render_nodes(&inside, parent, "", level));
            result.push_str(&mark_closing(mark, Opening::Markdown));
            plain = at + run.len();
        }
        at += run.len();
    }
    result.push_str(&render_nodes(&nodes[plain..], parent, "", level));
    Some(result)
}

/// `renderNodesWithMarkBoundaries`.
fn render_nodes(
    nodes: &[Arc<Node>],
    parent: Option<&Node>,
    separator: &str,
    level: usize,
) -> String {
    if let Some(linked) = render_linked_atoms(nodes, parent, level) {
        return linked;
    }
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
                before = mark_closing(mark, modes.get(*kind)) + &before;
            }
            active = MarkMap::default();
            modes = Modes::default();
            let content = render_node(node, parent, i, level);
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

        let mut text = encode_text(node, parent, line_start(nodes, i, parent));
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
                    text.push_str(&mark_closing(mark, modes.get(*kind)));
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
                let continues = next.is_some_and(|n| n.marks.iter().any(|m| m.kind == mark.kind));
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
                text.push_str(&mark_closing(mark, modes.get(*kind)));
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
