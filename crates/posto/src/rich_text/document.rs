//! Turning the document tree into elements.

use super::text_block::{Decorations, InlineContent, TextBlock, TextBoxes, TextMetrics};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{MarkKind, Node, NodeKind};
use std::ops::Range;

const BODY: TextMetrics = TextMetrics {
    font_size: px(15.),
    line_height: px(24.),
};
/// Space between top-level blocks.
const BLOCK_GAP: Pixels = px(14.);
const LIST_INDENT: Pixels = px(26.);

/// What a frame draws besides the document itself.
pub struct Frame<'a> {
    pub boxes: &'a TextBoxes,
    /// The selected range, empty for a caret.
    pub selection: Range<usize>,
    /// The caret shows only in the focused editor, and blinks.
    pub caret_visible: bool,
    /// Text the input method is still composing.
    pub composing: Option<Range<usize>>,
    pub matches: &'a [Range<usize>],
    pub current_match: Option<usize>,
    /// Draws the blocks with their own interface: images, components, HTML.
    pub custom: &'a dyn Fn(&Node, usize, &mut Window, &mut App) -> Option<AnyElement>,
}

#[derive(Clone)]
struct TextStyle {
    metrics: TextMetrics,
    font: Font,
    color: Hsla,
}

pub fn render_document(doc: &Node, frame: &Frame, window: &mut Window, cx: &mut App) -> Div {
    let style = TextStyle {
        metrics: BODY,
        font: font(cx.theme().font_family.clone()),
        color: cx.theme().foreground,
    };
    let empty = matches!(&doc.content[..], [only] if only.kind == NodeKind::Paragraph && only.content.is_empty());
    let placeholder = empty.then_some("Start writing…");
    frame.blocks(doc, 0, &style, BLOCK_GAP, placeholder, window, cx)
}

impl Frame<'_> {
    /// Stacks a node's children. `start` is where its content begins.
    #[allow(clippy::too_many_arguments)]
    fn blocks(
        &self,
        parent: &Node,
        start: usize,
        style: &TextStyle,
        gap: Pixels,
        placeholder: Option<&'static str>,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let mut position = start;
        let mut children = Vec::with_capacity(parent.content.len());
        for (index, node) in parent.content.iter().enumerate() {
            let top = match node.kind {
                _ if index == 0 => px(0.),
                NodeKind::Heading => gap + px(8.),
                _ => gap,
            };
            let block = self.block(node, position, style, placeholder, window, cx);
            children.push(div().w_full().mt(top).child(block));
            position += node.node_size();
        }
        v_flex().w_full().children(children)
    }

    fn block(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        placeholder: Option<&'static str>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if let Some(custom) = (self.custom)(node, position, window, cx) {
            return custom;
        }
        let start = position + 1;
        match node.kind {
            NodeKind::Heading => {
                let mut style = style.clone();
                style.metrics = heading_metrics(node);
                style.font.weight = FontWeight::BOLD;
                self.text(node, start, &style, None, window, cx)
                    .into_any_element()
            }
            NodeKind::CodeBlock => {
                let mut style = style.clone();
                style.metrics = TextMetrics {
                    font_size: px(13.),
                    line_height: px(20.),
                };
                style.font = font(cx.theme().mono_font_family.clone());
                let text = self.text(node, start, &style, None, window, cx);
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .child(text)
                    .into_any_element()
            }
            NodeKind::Blockquote => div()
                .w_full()
                .pl_4()
                .border_l(px(3.))
                .border_color(cx.theme().border)
                .child(self.blocks(node, start, style, BLOCK_GAP, None, window, cx))
                .into_any_element(),
            NodeKind::BulletList | NodeKind::OrderedList => {
                self.list(node, start, style, window, cx).into_any_element()
            }
            NodeKind::HorizontalRule => div()
                .w_full()
                .py_2()
                .child(div().h(px(1.)).w_full().bg(cx.theme().border))
                .into_any_element(),
            kind if kind.is_textblock() => self
                .text(node, start, style, placeholder, window, cx)
                .into_any_element(),
            // A container without its own look, or a block this editor can't show.
            _ if !node.content.is_empty() => self
                .blocks(node, start, style, BLOCK_GAP, None, window, cx)
                .into_any_element(),
            _ => unknown_block(node, cx).into_any_element(),
        }
    }

    fn list(
        &self,
        list: &Node,
        start: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let first = list
            .attrs
            .get("start")
            .and_then(|start| start.as_u64())
            .unwrap_or(1);
        let mut position = start;
        // Wide enough for the longest number, so every item lines up.
        let digits = (first + list.content.len() as u64).to_string().len() as f32;
        let indent = match list.kind {
            NodeKind::OrderedList => {
                LIST_INDENT.max(style.metrics.font_size * (digits * 0.65 + 0.9))
            }
            _ => LIST_INDENT,
        };
        let mut items = Vec::with_capacity(list.content.len());
        for (item, number) in list.content.iter().zip(first..) {
            let marker = match list.kind {
                NodeKind::OrderedList => format!("{number}."),
                _ => "•".to_string(),
            };
            items.push(
                h_flex()
                    .w_full()
                    .items_start()
                    .child(
                        div()
                            .flex_none()
                            .w(indent)
                            .pr_2()
                            .text_right()
                            .text_size(style.metrics.font_size)
                            .line_height(style.metrics.line_height)
                            .text_color(cx.theme().muted_foreground)
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().child(self.blocks(
                        item,
                        position + 1,
                        style,
                        px(4.),
                        None,
                        window,
                        cx,
                    ))),
            );
            position += item.node_size();
        }
        v_flex().w_full().gap_1().children(items)
    }

    fn text(
        &self,
        node: &Node,
        start: usize,
        style: &TextStyle,
        placeholder: Option<&'static str>,
        window: &mut Window,
        cx: &mut App,
    ) -> TextBlock {
        let theme = cx.theme();
        let (link, muted) = (theme.link, theme.muted_foreground);
        let end = start + node.content_size();
        let mut decorations = Decorations {
            selection_color: theme.selection,
            caret_color: theme.caret,
            code_color: theme.muted,
            ..Decorations::default()
        };
        if self.selection.is_empty() {
            let position = self.selection.start;
            decorations.caret = (self.caret_visible && start <= position && position <= end)
                .then(|| position.wrapping_sub(start));
        } else {
            decorations.selection = self.within(&self.selection, start, end, true);
        }
        for (index, range) in self.matches.iter().enumerate() {
            let strength = if self.current_match == Some(index) {
                0.55
            } else {
                0.22
            };
            if let Some(range) = self.within(range, start, end, false) {
                decorations
                    .matches
                    .push((range, theme.warning.opacity(strength)));
            }
        }
        let mono = font(theme.mono_font_family.clone());
        let run = |font: Font, color: Hsla, len: usize| TextRun {
            len,
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        if node.content.is_empty() {
            decorations.placeholder =
                placeholder.map(|text| (text.into(), run(style.font.clone(), muted, text.len())));
        }

        let mut content = Vec::with_capacity(node.content.len());
        let mut position = start;
        for child in &node.content {
            let size = child.node_size();
            if let Some(text) = &child.text {
                let mut run = run(style.font.clone(), style.color, text.len());
                let mut font_size = style.metrics.font_size;
                for mark in &child.marks {
                    match mark.kind {
                        MarkKind::Bold => run.font.weight = FontWeight::BOLD,
                        MarkKind::Italic => run.font.style = FontStyle::Italic,
                        MarkKind::Strike => {
                            run.strikethrough = Some(StrikethroughStyle {
                                thickness: px(1.),
                                color: None,
                            })
                        }
                        MarkKind::Code => {
                            run.font.family = mono.family.clone();
                            // Monospaced letters look larger than the text around them.
                            font_size = style.metrics.font_size * 0.9;
                            let from = position - start;
                            match decorations.code.last_mut() {
                                // One pill, even when only part of the code is also bold.
                                Some(last) if last.end == from => last.end = from + size,
                                _ => decorations.code.push(from..from + size),
                            }
                        }
                        MarkKind::Link => {
                            run.color = link;
                            run.underline = Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(link.opacity(0.4)),
                                wavy: false,
                            });
                        }
                    }
                }
                self.push_text(text, position, run, font_size, &mut content);
            } else if child.kind == NodeKind::HardBreak {
                content.push(InlineContent::Break);
            } else {
                let custom = (self.custom)(child, position, window, cx);
                let element = custom.unwrap_or_else(|| unknown_block(child, cx).into_any_element());
                content.push(InlineContent::Element(element));
            }
            position += size;
        }
        TextBlock::new(start, style.metrics, content, decorations, self.boxes)
    }

    /// Adds text, underlining the part still being composed.
    fn push_text(
        &self,
        text: &str,
        position: usize,
        run: TextRun,
        font_size: Pixels,
        content: &mut Vec<InlineContent>,
    ) {
        let composing = self
            .composing
            .as_ref()
            .and_then(|range| self.within(range, position, position + text.len(), false))
            .unwrap_or(0..0);
        let mut push = |range: Range<usize>, composing: bool| {
            if range.is_empty() {
                return;
            }
            let mut run = TextRun {
                len: range.len(),
                ..run.clone()
            };
            if composing {
                run.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(run.color),
                    wavy: false,
                });
            }
            content.push(InlineContent::Text(
                text[range].to_string().into(),
                run,
                font_size,
            ));
        };
        push(0..composing.start, false);
        push(composing.clone(), true);
        push(composing.end..text.len(), false);
    }

    /// The part of `range` inside `start..end`, relative to `start`. With
    /// `past_end`, a range running past the block reaches one beyond its end.
    fn within(
        &self,
        range: &Range<usize>,
        start: usize,
        end: usize,
        past_end: bool,
    ) -> Option<Range<usize>> {
        if range.end < start || range.start > end {
            return None;
        }
        let from = range.start.max(start) - start;
        let to = if past_end && range.end > end {
            end - start + 1
        } else {
            range.end.min(end) - start
        };
        (from < to).then_some(from..to)
    }
}

fn heading_metrics(node: &Node) -> TextMetrics {
    let level = node
        .attrs
        .get("level")
        .and_then(|level| level.as_u64())
        .unwrap_or(1);
    let (font_size, line_height) = match level {
        1 => (22., 30.),
        2 => (19., 26.),
        3 => (16.5, 24.),
        _ => (15., 22.),
    };
    TextMetrics {
        font_size: px(font_size),
        line_height: px(line_height),
    }
}

fn unknown_block(node: &Node, cx: &App) -> Div {
    h_flex()
        .gap_1()
        .px_2()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::SquareCode).xsmall())
        .child(format!("{:?}", node.kind))
}
