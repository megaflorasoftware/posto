//! Turning the document tree into elements.

use super::drop::NodeBoxes;
use super::look::{self, TextStyle};
use super::nodes::NodeHost;
use super::spelling::Misspellings;
use super::text_block::{Decorations, InlineContent, TextBlock, TextBoxes};
use super::view::RichText;
use crate::theme::{hsla, ActiveColors as _, Part, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_engine::body::{NodeId, NodeIds};
use posto_richtext::model::{MarkKind, Node, NodeKind};
use posto_richtext::state::{gap_valid, Selection};
use serde_json::Value;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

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
    /// How far out of focus to draw the text.
    pub blur: Pixels,
    /// Components that show their props.
    pub unfolded: &'a HashSet<NodeId>,
}

pub fn render_document(frame: &Frame, window: &mut Window, cx: &mut App) -> Div {
    let doc = frame.doc;
    let style = look::body(cx);
    let empty = matches!(&doc.content[..], [only] if only.kind == NodeKind::Paragraph && only.content.is_empty());
    let placeholder = empty.then_some("Start writing…");
    let gap = look::block_gap(cx);
    let page = frame.blocks(doc, 0, &style, gap, placeholder, window, cx);
    page.when_some(look::page_width(cx), |page, width| {
        page.max_w(width).mx_auto()
    })
}

impl Frame<'_> {
    /// Whether a caret can stand between two blocks, as neither takes text.
    pub(super) fn takes_gap(&self, position: usize) -> bool {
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
                NodeKind::Heading => look::heading_gap(node, gap, cx),
                _ => gap,
            };
            let valid = self.takes_gap(position);
            if index > 0 || valid {
                let space = self.gap(position, height, valid, cx);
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
                let style = look::heading(node, style, cx);
                let text = self.text(node, start, &style, None, window, cx);
                let text = text.aligned(look::heading_align(node, cx));
                look::heading_frame(node, text, cx).into_any_element()
            }
            NodeKind::CodeBlock => {
                let style = look::code_block(style, cx);
                let text = self.text(node, start, &style, None, window, cx);
                look::code_block_frame(cx).child(text).into_any_element()
            }
            NodeKind::Blockquote => {
                let (style, gap) = (look::quote(style, cx), look::block_gap(cx));
                let content = self.blocks(node, start, &style, gap, None, window, cx);
                look::quote_frame(cx).child(content).into_any_element()
            }
            NodeKind::BulletList | NodeKind::OrderedList => {
                self.list(node, start, style, window, cx).into_any_element()
            }
            kind if kind.is_textblock() => self
                .text(node, start, style, placeholder, window, cx)
                .into_any_element(),
            // A container without its own look, or a block this editor can't show.
            _ if !node.content.is_empty() => self
                .blocks(node, start, style, look::block_gap(cx), None, window, cx)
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
        let placeholder = empty.then_some("Add text or components");
        self.blocks(slot, start, style, gap, placeholder, window, cx)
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
            let checked = item.attrs.get("checked").and_then(Value::as_bool);
            let done = cx
                .look(Part::DoneTask)
                .color
                .filter(|_| checked == Some(true));
            let item_style = TextStyle {
                color: done.map_or(style.color, hsla),
                ..style.clone()
            };
            let marker = match checked {
                Some(checked) => h_flex()
                    .h(style.metrics.line_height)
                    .justify_end()
                    .child(self.checkbox(checked, position, cx))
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
                            .font_family(style.font.family.clone())
                            .text_color(look::marker_color(cx))
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().child(self.blocks(
                        item,
                        position + 1,
                        &item_style,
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
    fn checkbox(&self, checked: bool, position: usize, cx: &App) -> AnyElement {
        let editor = self.editor.clone();
        let check = move |checked: bool, cx: &mut App| {
            editor
                .update(cx, |editor, cx| editor.check_task(position, checked, cx))
                .ok();
        };
        let look = cx.look(Part::Checkbox);
        if look.radius.is_none() && look.background.is_none() {
            return Checkbox::new(("task", position))
                .checked(checked)
                .tab_stop(false)
                .aria_label("Done")
                .on_click(move |checked, _, cx| check(*checked, cx))
                .into_any_element();
        }
        // The kit's own takes neither of these from a theme.
        let accent = cx.color(Token::InteractiveAccent);
        let filled = look.background.map_or(accent, hsla);
        div()
            .id(("task", position))
            .role(Role::CheckBox)
            .aria_label("Done")
            .aria_toggled(checked.into())
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(
                look.radius
                    .map_or(cx.radius_small(), |radius| px(radius.min(8.))),
            )
            .border_1()
            .border_color(cx.color(Token::TextFaint))
            .when(checked, |mark| {
                mark.bg(filled)
                    .border_color(filled)
                    .text_color(cx.color(Token::TextOnAccent))
                    .child(Icon::new(IconName::Check).with_size(px(12.)))
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, _, cx| check(!checked, cx))
            .into_any_element()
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
        let muted = cx.color(Token::TextMuted);
        let (code_color, code_radius, code_line) = look::code_pill(cx);
        let end = start + node.content_size();
        let mut decorations = Decorations {
            selection_color: cx.color(Token::TextSelection),
            caret_color: cx.color(Token::CaretColor),
            code_color,
            code_radius,
            code_line,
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
        let found = cx.color(Token::HighlightBackground);
        for (index, range) in self.matches.iter().enumerate() {
            let strength = match self.current_match == Some(index) {
                true => 1.,
                false => OTHER_MATCHES,
            };
            if let Some(range) = self.within(range, start, end, false) {
                decorations.matches.push((range, found.opacity(strength)));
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
        decorations.misspelled_color = cx.color(Token::TextError);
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
                let has = |kind| child.marks.iter().any(|mark| mark.kind == kind);
                let marks = look::Marked {
                    bold: has(MarkKind::Bold),
                    italic: has(MarkKind::Italic),
                    code: has(MarkKind::Code),
                    link: has(MarkKind::Link),
                };
                let (font, color, font_size) = look::marked(&marks, style, cx);
                let mut run = run(font, color, text.len());
                if has(MarkKind::Strike) {
                    run.strikethrough = Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    });
                }
                if marks.link && look::underlines_links(cx) {
                    run.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color.opacity(0.4)),
                        wavy: false,
                    });
                }
                if marks.code {
                    let from = position - start;
                    match decorations.code.last_mut() {
                        // One pill, even when only part of the code is also bold.
                        Some(last) if last.end == from => last.end = from + size,
                        _ => decorations.code.push(from..from + size),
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
        TextBlock::new(
            start,
            style.metrics,
            style.font.clone(),
            content,
            decorations,
            self.boxes,
        )
        .blurred(self.blur)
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

/// How strongly what was found is marked, beside the one the search is at.
const OTHER_MATCHES: f32 = 0.4;

fn unknown_block(node: &Node, cx: &App) -> Div {
    h_flex()
        .gap_1()
        .px_2()
        .rounded(cx.radius())
        .border_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .text_xs()
        .text_color(cx.color(Token::TextMuted))
        .child(Icon::new(IconName::SquareCode).xsmall())
        .child(format!("{:?}", node.kind))
}
