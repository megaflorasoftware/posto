//! Copy, cut and paste, plus the link mark's paste rule and autolink.
//!
//! This follows prosemirror-view's clipboard (`clipboard.ts` and the
//! copy/cut/paste handlers in `input.ts`) with the props the editor's
//! extensions register: TipTap's clipboard text serializer, Link's
//! link-on-paste handler and the ordered list's plain-text list paste.
//! HTML goes through html5ever and a port of ProseMirror's DOM parser with
//! the schema's parse rules, so pasted HTML lands the way it does in the
//! TypeScript editor.

mod dom;
mod link;
pub mod linkify;
mod parse;
mod rules;
mod schema_dom;
mod slices;
mod templates;

use crate::model::Fragment;
use crate::model::{Node, NodeKind, ResolvedPos, Slice};
use crate::state::{EditorState, Transaction, UiEvent};
use dom::{DomNode, Element};
use parse::{parse_slice, ParseOptions, PreserveWs};
use posto_core::BodySyntax;
use schema_dom::PastedComponents;
use serde_json::Value;
use std::sync::Arc;
use templates::{raw_node, Part};

pub use link::should_auto_link;

/// What a copy or cut puts on the clipboard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardData {
    pub text: String,
    pub html: String,
}

/// What a paste offers. `plain` is a paste with Shift held (paste as plain
/// text).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PasteInput {
    pub text: Option<String>,
    pub html: Option<String>,
    pub plain: bool,
}

/// The clipboard contents for the selection; `None` when it is empty.
pub fn copy(state: &EditorState) -> Option<ClipboardData> {
    let selection = state.selection;
    if selection.empty() {
        return None;
    }
    let slice = selection.content(&state.doc);
    let html = serialize_for_clipboard(&slice);
    let text = clipboard_text(&state.doc, selection.from(), selection.to());
    Some(ClipboardData { text, html })
}

/// Like [`copy`], plus the transaction deleting the selection.
pub fn cut(state: &EditorState) -> Option<(ClipboardData, Transaction)> {
    let data = copy(state)?;
    let mut tr = state.tr();
    // A selection that can't be deleted still copies, as in the browser.
    let _ = tr.delete_selection();
    tr.scroll_into_view();
    tr.meta.ui_event = Some(UiEvent::Cut);
    Some((data, tr))
}

/// Whether the editor took the paste (the DOM event's `defaultPrevented`),
/// and the transaction to dispatch, if any.
pub fn paste(state: &EditorState, input: &PasteInput) -> (bool, Option<Transaction>) {
    let text = input.text.as_deref().unwrap_or("");
    let raw_html = input.html.as_deref().unwrap_or("");
    let html = (!raw_html.is_empty()).then_some(raw_html);
    let Ok(context) = state.doc.resolve(state.selection.from()) else {
        return (false, None);
    };
    let slice = parse_from_clipboard(state, text, html, input.plain, &context);

    // `handlePaste` props, in plugin order. Link's comes first (its
    // extension has the highest priority); the ordered list's only takes
    // plain text. The code block's VS Code handler needs clipboard data
    // this input doesn't carry.
    let empty = Slice::empty();
    if let Some(tr) = link::paste_handler(state, slice.as_ref().unwrap_or(&empty)) {
        return (true, Some(tr));
    }
    if raw_html.trim().is_empty() {
        if let Some(tr) = link::ordered_list_paste(state, text) {
            return (true, Some(tr));
        }
    }

    let Some(slice) = slice else {
        return (false, None);
    };
    let mut tr = state.tr();
    let single = slice.open_start == 0 && slice.open_end == 0 && slice.content.len() == 1;
    let result = if single {
        tr.replace_selection_with(slice.content[0].clone(), input.plain)
            .map(|_| ())
    } else {
        tr.replace_selection(slice).map(|_| ())
    };
    if result.is_err() {
        return (false, None);
    }
    tr.scroll_into_view();
    tr.meta.ui_event = Some(UiEvent::Paste);
    // TipTap's paste rules skip content copied from a ProseMirror editor.
    tr.meta.pasted_from_editor = raw_html.contains("data-pm-slice");
    (true, Some(tr))
}

/// TipTap's `createNodeFromContent` for a string: HTML parsed with the
/// schema's parse rules as a slice, whitespace preserved ("full"). MDX
/// rules are included, so MDX markup parses as MDX nodes.
pub fn parse_html_content(html: &str) -> Fragment {
    parse_html_content_with(html, &BodySyntax::MDX)
}

/// [`parse_html_content`] for a document that has these components, or no
/// nodes.
pub fn parse_html_content_with(html: &str, syntax: &BodySyntax) -> Fragment {
    let mut body = dom::parse_document_body(html);
    remove_whitespace_nodes(&mut body);
    parse_slice(
        &body,
        ParseOptions {
            preserve_whitespace: Some(PreserveWs::Full),
            context: None,
            ignore_trailing_br: false,
            components: PastedComponents::of(syntax),
        },
    )
    .content
}

/// Extensions with TipTap paste rules. Each is its own plugin, so each runs
/// as its own normalizer (see `state::Normalizer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteRuleGroup {
    Link,
    HtmlInline,
    HtmlBlock,
    Image,
    BlockImage,
    Strike,
    Italic,
    Code,
    Bold,
}

/// One extension's paste rules over the text a paste inserted (TipTap's
/// `pasteRulesPlugin` appendTransaction).
pub(crate) fn paste_rule(
    group: PasteRuleGroup,
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    rules::paste_rule(group, trs, old, new)
}

/// Link's autolink: a URL followed by whitespace becomes a link.
pub(crate) fn autolink(
    trs: &[Transaction],
    old: &EditorState,
    new: &EditorState,
) -> Option<Transaction> {
    link::autolink(trs, old, new)
}

/* --- Copy. -------------------------------------------------------------- */

/// `serializeForClipboard`'s HTML: the slice's content with the open
/// depths and the ancestors it was cut from recorded in `data-pm-slice`.
fn serialize_for_clipboard(slice: &Slice) -> String {
    let mut context: Vec<Value> = Vec::new();
    let mut content = slice.content.clone();
    let mut open_start = slice.open_start;
    let mut open_end = slice.open_end;
    while open_start > 1 && open_end > 1 && content.len() == 1 && content[0].child_count() == 1 {
        open_start -= 1;
        open_end -= 1;
        let node = content[0].clone();
        context.push(Value::String(node.kind.name().to_string()));
        // ProseMirror writes null when the node still has its type's
        // default attribute object; nodes of types without attributes
        // always do.
        if node.kind.attr_defaults().is_empty() {
            context.push(Value::Null);
        } else {
            context.push(Value::Object(node.attrs.clone()));
        }
        content = node.content.clone();
    }
    let mut wrap = Element::new("div");
    schema_dom::serialize_fragment(&content, &mut wrap.children);
    if let Some(DomNode::Element(first)) = wrap.children.first_mut() {
        let json = serde_json::to_string(&context).unwrap_or_else(|_| "[]".into());
        first.set_attr("data-pm-slice", &format!("{open_start} {open_end} {json}"));
    }
    wrap.inner_html()
}

/// TipTap's `clipboardTextSerializer`: `getTextBetween` with "\n\n" before
/// every block after the start and the hard break's text.
pub(crate) fn clipboard_text(doc: &Arc<Node>, from: usize, to: usize) -> String {
    let mut text = String::new();
    doc.nodes_between(from, to, |node, pos, parent, _| {
        if node.is_block() && pos > from {
            text.push_str("\n\n");
        }
        if node.kind == NodeKind::HardBreak {
            if parent.is_some() {
                text.push('\n');
            }
            return false;
        }
        // TypeScript leaves out what isn't text.
        if matches!(node.kind, NodeKind::RawBlock | NodeKind::RawInline) {
            let source = node.attrs.get("source").and_then(Value::as_str);
            text.push_str(source.unwrap_or(""));
        }
        if node.is_text() {
            let value = node.text_str();
            let start = from.max(pos) - pos;
            let end = to.saturating_sub(pos).min(value.len());
            if start < end {
                let start = floor_boundary(value, start);
                let end = floor_boundary(value, end);
                text.push_str(&value[start..end]);
            }
        }
        true
    });
    text
}

fn floor_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/* --- Paste. ------------------------------------------------------------- */

/// `parseFromClipboard`: the slice a paste inserts, or `None` when there
/// is nothing to paste.
fn parse_from_clipboard(
    state: &EditorState,
    text: &str,
    html: Option<&str>,
    plain: bool,
    context: &ResolvedPos,
) -> Option<Slice> {
    let in_code = context.parent().kind.is_code();
    if html.is_none() && text.is_empty() {
        return None;
    }
    let as_text = !text.is_empty() && (plain || in_code || html.is_none());
    let mut dom = if as_text {
        if in_code {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            return Some(Slice::new(
                vec![Arc::new(Node::text(text, Vec::new()))],
                0,
                0,
            ));
        }
        // Plain text becomes one paragraph per line, carrying the marks at
        // the cursor through an HTML round trip as ProseMirror does.
        let marks = context.marks();
        let mut div = Element::new("div");
        for part in templates::parts(text, state.config.syntax.templates) {
            let text = match part {
                Part::Text(text) => text,
                Part::Block(source) => {
                    let block = raw_node(NodeKind::RawBlock, source, Vec::new());
                    div.children.push(schema_dom::serialize_node(&block));
                    continue;
                }
            };
            for block in split_lines(text) {
                let mut p = Element::new("p");
                if !block.is_empty() {
                    p.children.push(schema_dom::serialize_node(&Node::text(
                        block,
                        marks.clone(),
                    )));
                }
                div.children.push(DomNode::Element(p));
            }
        }
        div
    } else {
        let mut body = read_html(html.unwrap_or(""));
        restore_replaced_spaces(&mut body);
        body
    };

    let slice_data = dom
        .query(&|el| el.has_attr("data-pm-slice"))
        .and_then(|el| el.attr("data-pm-slice"))
        .and_then(parse_slice_data);
    if let Some(data) = &slice_data {
        for _ in 0..data.wrappers {
            let Some(child) = dom.first_element_child().cloned() else {
                break;
            };
            dom = child;
        }
    }

    let preserve = if as_text || slice_data.is_some() {
        PreserveWs::Yes
    } else {
        PreserveWs::No
    };
    let slice = parse_slice(
        &dom,
        ParseOptions {
            preserve_whitespace: Some(preserve),
            context: Some(context),
            ignore_trailing_br: true,
            components: PastedComponents::of(&state.config.syntax),
        },
    );
    let from_editor = slice_data.is_some();
    let slice = match slice_data {
        Some(data) => slices::add_context(
            slices::close_slice(slice, data.open_start, data.open_end),
            &data.context,
        ),
        None => {
            let slice = Slice::max_open(slices::normalize_siblings(slice.content, context), true);
            if slice.open_start > 0 || slice.open_end > 0 {
                let mut open_start = 0;
                let mut node = slice.content.first().cloned();
                while open_start < slice.open_start {
                    match node {
                        Some(n) if !n.kind.is_isolating() => {
                            open_start += 1;
                            node = n.first_child().cloned();
                        }
                        _ => break,
                    }
                }
                let mut open_end = 0;
                let mut node = slice.content.last().cloned();
                while open_end < slice.open_end {
                    match node {
                        Some(n) if !n.kind.is_isolating() => {
                            open_end += 1;
                            node = n.last_child().cloned();
                        }
                        _ => break,
                    }
                }
                slices::close_slice(slice, open_start, open_end)
            } else {
                slice
            }
        }
    };
    if from_editor {
        return Some(slice);
    }
    let content = templates::read(&slice.content, state.config.syntax.templates);
    Some(Slice::new(content, slice.open_start, slice.open_end))
}

/// Splits pasted text at line breaks, collapsing runs of them, as
/// `text.split(/(?:\r\n?|\n)+/)`.
fn split_lines(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_break = false;
    for (index, c) in text.char_indices() {
        let is_break = c == '\r' || c == '\n';
        if is_break && !in_break {
            parts.push(&text[start..index]);
        }
        if !is_break && in_break {
            start = index;
        }
        in_break = is_break;
    }
    parts.push(if in_break { "" } else { &text[start..] });
    parts
}

struct SliceData {
    open_start: usize,
    open_end: usize,
    wrappers: usize,
    context: String,
}

/// Reads `data-pm-slice`: `^(\d+) (\d+)(?: -(\d+))? (.*)`.
fn parse_slice_data(value: &str) -> Option<SliceData> {
    fn number(s: &str) -> Option<(usize, &str)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        if end == 0 {
            return None;
        }
        Some((s[..end].parse().ok()?, &s[end..]))
    }
    let (open_start, rest) = number(value)?;
    let rest = rest.strip_prefix(' ')?;
    let (open_end, rest) = number(rest)?;
    let (wrappers, rest) = match rest.strip_prefix(" -").and_then(number) {
        Some((wrappers, after)) if after.starts_with(' ') => (wrappers, after),
        _ => (0, rest),
    };
    let rest = rest.strip_prefix(' ')?;
    let context = rest
        .split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .next()
        .unwrap_or("");
    Some(SliceData {
        open_start,
        open_end,
        wrappers,
        context: context.to_string(),
    })
}

/// Elements that only parse inside a table, and the wrappers that let
/// `innerHTML` keep them.
fn wrap_for(tag: &str) -> &'static [&'static str] {
    match tag {
        "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => &["table"],
        "col" => &["table", "colgroup"],
        "tr" => &["table", "tbody"],
        "td" | "th" => &["table", "tbody", "tr"],
        _ => &[],
    }
}

/// `readHTML`: drops leading `<meta>` tags and parses the rest into a
/// detached `<body>`.
fn read_html(html: &str) -> Element {
    let mut html = html;
    loop {
        let trimmed = html.trim_start();
        let lower = trimmed.get(..6).map(str::to_ascii_lowercase);
        if lower.as_deref() != Some("<meta ") {
            break;
        }
        match trimmed.find('>') {
            Some(end) => html = &trimmed[end + 1..],
            None => break,
        }
    }
    let first_tag = first_tag_name(html);
    let wrap = first_tag.as_deref().map_or(&[][..], wrap_for);
    let source = if wrap.is_empty() {
        html.to_string()
    } else {
        let open: String = wrap.iter().map(|n| format!("<{n}>")).collect();
        let close: String = wrap.iter().rev().map(|n| format!("</{n}>")).collect();
        format!("{open}{html}{close}")
    };
    let mut element = dom::parse_body_fragment(&source);
    for name in wrap {
        if let Some(inner) = element.query(&|e| e.name == *name).cloned() {
            element = inner;
        }
    }
    element
}

/// The name in the first `<([a-z][^>\s]+)` of the HTML, lowercased.
fn first_tag_name(html: &str) -> Option<String> {
    let bytes = html.as_bytes();
    for (index, _) in html.match_indices('<') {
        let rest = &html[index + 1..];
        let mut chars = rest.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if !first.is_ascii_alphabetic() {
            continue;
        }
        let name: String = rest
            .chars()
            .skip(1)
            .take_while(|c| *c != '>' && !c.is_whitespace())
            .collect();
        if name.is_empty() {
            continue;
        }
        let _ = bytes;
        return Some(format!("{first}{name}").to_ascii_lowercase());
    }
    None
}

/// WebKit puts non-breaking spaces wrapped in
/// `<span class="Apple-converted-space">` on the clipboard where the text
/// had plain spaces; turn them back.
fn restore_replaced_spaces(element: &mut Element) {
    for child in &mut element.children {
        if let DomNode::Element(inner) = child {
            let converted = inner.has_class("Apple-converted-space")
                && inner.name == "span"
                && inner.children.len() == 1
                && inner.text_content() == "\u{A0}";
            if converted {
                *child = DomNode::Text(" ".to_string());
            } else {
                restore_replaced_spaces(inner);
            }
        }
    }
}

/// TipTap's `elementFromString` drops text nodes that are only a newline
/// (or a newline and two spaces), the indentation of pretty-printed HTML.
fn remove_whitespace_nodes(element: &mut Element) {
    element.children.retain(|child| match child {
        DomNode::Text(text) => {
            !(text == "\n"
                || (text.len() == 3
                    && text.starts_with('\n')
                    && text[1..].chars().all(linkify::is_js_space)))
        }
        _ => true,
    });
    for child in &mut element.children {
        if let DomNode::Element(inner) = child {
            remove_whitespace_nodes(inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_like_the_regex() {
        assert_eq!(split_lines("a\r\nb\r\n\r\nc"), vec!["a", "b", "c"]);
        assert_eq!(split_lines("line\n"), vec!["line", ""]);
        assert_eq!(split_lines("\n"), vec!["", ""]);
        assert_eq!(split_lines("plain"), vec!["plain"]);
    }

    #[test]
    fn reads_slice_data() {
        let data = parse_slice_data("1 2 -1 [\"blockquote\",null]");
        let data = data.expect("slice data");
        assert_eq!((data.open_start, data.open_end, data.wrappers), (1, 2, 1));
        assert_eq!(data.context, "[\"blockquote\",null]");
        assert!(parse_slice_data("x 1 []").is_none());
    }

    #[test]
    fn parses_html_content() {
        let content = parse_html_content("<p>a</p>\n<p>b <em>c</em></p>");
        let json = serde_json::to_string(&content).unwrap_or_default();
        assert_eq!(
            json,
            r#"[{"type":"paragraph","content":[{"type":"text","text":"a"}]},{"type":"paragraph","content":[{"type":"text","text":"b "},{"type":"text","marks":[{"type":"italic"}],"text":"c"}]}]"#
        );
    }
}
