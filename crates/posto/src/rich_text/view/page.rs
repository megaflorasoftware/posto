//! Page Up and Page Down: a screen at a time, as a web view scrolls them.

use super::RichText;
use crate::rich_text::keys::{Page, PageCaret};
use gpui_kit::{prelude::*, *};
use posto_richtext::state::Selection;

impl RichText {
    pub(super) fn page(&mut self, page: Page, cx: &mut Context<Self>) {
        let view = self.scroll.bounds();
        let visible = (view.size.height - self.covered()).max(px(1.));
        // WebKit's step: most of the screen, keeping a little of the last
        // one in sight.
        let step = (visible * 0.875).max(visible - px(40.)).max(px(1.));
        let step = if page.down { step } else { -step };
        let offset = self.scroll.offset();
        let lowest = -self.scroll.max_offset().y;
        let y = (offset.y - step).max(lowest).min(px(0.));
        self.scroll.set_offset(point(offset.x, y));
        cx.notify();

        let extend = match page.caret {
            PageCaret::Stays => return,
            PageCaret::Moves => false,
            PageCaret::Extends => true,
        };
        // The caret keeps its place on the screen, so it travels as far as
        // the page did.
        let selection = self.state.selection;
        let Some(caret) = self.boxes.caret(selection.head) else {
            return;
        };
        let x = *self.column.get_or_insert(caret.left());
        let Some(target) = self.boxes.position_at(point(x, caret.center().y + step)) else {
            return;
        };
        let doc = &self.state.doc;
        let moved = match extend {
            true => Selection::text(doc, selection.anchor, target),
            false => Selection::cursor(target),
        };
        let column = self.column;
        self.select(moved, cx);
        self.column = column;
    }
}
