use super::document::{render_document, Frame};
use super::text_block::TextBoxes;
use gpui_kit::{prelude::*, *};
use posto_richtext::model::Node;
use std::ops::Range;
use std::sync::Arc;

pub struct RichText {
    doc: Arc<Node>,
    /// Where the selection started and where the caret is.
    selection: (usize, usize),
    selecting: bool,
    focus: FocusHandle,
    boxes: TextBoxes,
}

impl RichText {
    pub fn new(doc: Arc<Node>, cx: &mut Context<Self>) -> Self {
        Self {
            doc,
            selection: (1, 1),
            selecting: false,
            focus: cx.focus_handle(),
            boxes: TextBoxes::default(),
        }
    }

    fn selected(&self) -> Range<usize> {
        let (anchor, head) = self.selection;
        anchor.min(head)..anchor.max(head)
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(position) = self.boxes.position_at(event.position) else {
            return;
        };
        let anchor = if event.modifiers.shift {
            self.selection.0
        } else {
            position
        };
        self.selection = (anchor, position);
        self.selecting = true;
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(position) = self.boxes.position_at(event.position) {
            self.selection.1 = position;
            cx.notify();
        }
    }
}

impl Focusable for RichText {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RichText {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.boxes.clear();
        let frame = Frame {
            boxes: &self.boxes,
            selection: self.selected(),
            caret_visible: self.focus.is_focused(window),
            composing: None,
            matches: &[],
            current_match: None,
            custom: &|_, _, _, _| None,
        };
        let document = render_document(&self.doc, &frame, window, cx);
        div()
            .id("rich-text")
            .key_context("RichText")
            .track_focus(&self.focus)
            .w_full()
            .min_h_full()
            .p_4()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .child(document)
    }
}
