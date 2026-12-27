//! Turning the document tree into elements.

use super::components::{ComponentView, Density};
use super::drop::NodeBoxes;
use super::node_ids::{NodeId, NodeIds};
use super::nodes::NodeHost;
use super::spelling::Misspellings;
use super::text_block::{Decorations, InlineContent, TextBlock, TextBoxes, TextMetrics};
use super::view::RichText;
use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_richtext::model::{MarkKind, Node, NodeKind};
use posto_richtext::state::{gap_valid, Selection};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

const BODY: TextMetrics = TextMetrics {
    font_size: px(15.),
    line_height: px(24.),
};
/// Space between top-level blocks.
const BLOCK_GAP: Pixels = px(14.);
const LIST_INDENT: Pixels = px(26.);

/// What a frame draws besides the document itself.
pub struct Frame<'a> {
    pub doc: &'a Arc<Node>,
    pub boxes: &'a TextBoxes,
    pub nodes: &'a NodeBoxes,
    /// The node being dragged elsewhere.
    pub dragged: Option<NodeId>,
    pub selection: Selection,
    /// The caret shows only in the focused editor, and blinks.
    pub caret_visible: bool,
    /// Text the input method is still composing.
    pub composing: Option<Range<usize>>,
    pub matches: &'a [Range<usize>],
    pub current_match: Option<usize>,
    pub misspellings: &'a Misspellings,
    /// The caret, while a word is being typed there, which isn't marked yet.
    pub typing_at: Option<usize>,
    pub editor: WeakEntity<RichText>,
    pub host: Rc<dyn NodeHost>,
    pub ids: &'a NodeIds,
    /// Cards whose props are hidden.
    pub folded: &'a HashSet<NodeId>,
    /// How far out of focus to draw the text.
    pub blur: Pixels,
    pub view: ComponentView,
    /// How components place what they hold.
    pub densities: &'a RefCell<HashMap<NodeId, Density>>,
    /// Cards whose props are shown, for [`ComponentView::Cards`].
    pub unfolded: &'a HashSet<NodeId>,
    /// The only component shown, for [`ComponentView::Outline`].
    pub opened: Option<NodeId>,
    /// A component is being dragged, so the others are drawn small.
    pub small: bool,
}

#[derive(Clone)]
pub(super) struct TextStyle {
    metrics: TextMetrics,
    font: Font,
    color: Hsla,
}

pub fn render_document(frame: &Frame, window: &mut Window, cx: &mut App) -> Div {
    let doc = frame.doc;
    let style = TextStyle {
        metrics: BODY,
        font: font(cx.theme().font_family.clone()),
        color: cx.theme().foreground,
    };
    let empty = matches!(&doc.content[..], [only] if only.kind == NodeKind::Paragraph && only.content.is_empty());
    let placeholder = empty.then_some("Start writing…");
    if let Some(opened) = frame.opened_component(&style, window, cx) {
        return opened;
    }
    frame.blocks(doc, 0, &style, BLOCK_GAP, placeholder, window, cx)
}

impl Frame<'_> {
    /// Whether a caret can stand between two blocks, as neither takes text.
    fn takes_gap(&self, position: usize) -> bool {
        self.doc
            .resolve(position)
            .is_ok_and(|position| gap_valid(&position))
    }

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
        let mut children = Vec::with_capacity(parent.content.len() * 2 + 1);
        for (index, node) in parent.content.iter().enumerate() {
            let height = match node.kind {
                _ if index == 0 => px(0.),
                NodeKind::Heading => gap + px(8.),
                _ => gap,
            };
            let valid = self.takes_gap(position);
            if index > 0 || valid {
                let space = self.gap(position, height, valid, cx);
                let holds_components = matches!(parent.kind, NodeKind::Doc | NodeKind::MdxSlot);
                let adds = holds_components && self.view != ComponentView::Current && !self.small;
                let line = (adds && index > 0).then(|| self.insert_line(position, cx));
                let space = space.children(line);
                children.push(space.into_any_element());
            }
            children.push(self.block(node, position, style, placeholder, window, cx));
            position += node.node_size();
        }
        if !parent.content.is_empty() && self.takes_gap(position) {
            children.push(self.gap(position, px(0.), true, cx).into_any_element());
        }
        v_flex().w_full().children(children)
    }

    pub(super) fn block(
        &self,
        node: &Node,
        position: usize,
        style: &TextStyle,
        placeholder: Option<&'static str>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if let Some(special) = self.special_block(node, position, style, window, cx) {
            return special;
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

    /// A component slot's content, with this between its blocks.
    pub(super) fn stacked(
        &self,
        slot: &Node,
        start: usize,
        style: &TextStyle,
        gap: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let empty = matches!(&slot.content[..], [only] if only.content.is_empty());
        // Rows and the like have no space between blocks, nor for a sentence.
        let hint = match gap > px(0.) {
            true => "Write here, or add a component",
            false => "Text…",
        };
        let placeholder = empty.then_some(hint);
        self.blocks(slot, start, style, gap, placeholder, window, cx)
    }

    /// A component slot's content.
    pub(super) fn slot_content(
        &self,
        slot: &Node,
        start: usize,
        style: &TextStyle,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        self.blocks(slot, start, style, BLOCK_GAP, None, window, cx)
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
            let marker = match item.attrs.get("checked").and_then(Value::as_bool) {
                Some(checked) => h_flex()
                    .h(style.metrics.line_height)
                    .justify_end()
                    .child(self.checkbox(checked, position))
                    .into_any_element(),
                None => marker.into_any_element(),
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

    /// A task's checkbox, in place of its bullet or number.
    fn checkbox(&self, checked: bool, position: usize) -> Checkbox {
        let editor = self.editor.clone();
        Checkbox::new(("task", position))
            .checked(checked)
            .tab_stop(false)
            .aria_label("Done")
            .on_click(move |checked, _, cx| {
                editor
                    .update(cx, |editor, cx| editor.check_task(position, *checked, cx))
                    .ok();
            })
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
        if self.selection.is_gap() || self.selection.is_node() {
            // Drawn by the gap or the node.
        } else if self.selection.empty() {
            let position = self.selection.head;
            decorations.caret = (self.caret_visible && start <= position && position <= end)
                .then(|| position.wrapping_sub(start));
        } else {
            decorations.selection = self.within(
                &(self.selection.from()..self.selection.to()),
                start,
                end,
                true,
            );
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
        let typing = |range: &&Range<usize>| {
            let at = self.typing_at;
            at.is_some_and(|at| range.start <= at && at <= range.end)
        };
        decorations.misspelled = (self.misspellings.within(start, end).iter())
            .filter(|range| !typing(range))
            .map(|range| range.start - start..range.end - start)
            .collect();
        decorations.misspelled_color = misspelled_color(theme.is_dark());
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
                let special = self.special_inline(child, position, window, cx);
                content.push(special.unwrap_or_else(|| {
                    InlineContent::Element(unknown_block(child, cx).into_any_element())
                }));
            }
            position += size;
        }
        TextBlock::new(start, style.metrics, content, decorations, self.boxes).blurred(self.blur)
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

/// The system's red, which macOS marks misspelled words in.
fn misspelled_color(dark: bool) -> Hsla {
    rgb(if dark { 0xff453a } else { 0xff3b30 }).into()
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
