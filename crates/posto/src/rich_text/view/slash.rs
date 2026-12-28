//! The menu that "/" opens in the text, to turn a block into another kind or
//! to add a component.

use super::{AddComponent, RichText, RichTextEvent};
use crate::rich_text::keys::Press;
use crate::theme::{ActiveColors as _, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_engine::body::components;
use posto_engine::body::slash::{self, found, Adds, SlashIcon, SlashItem};
use posto_richtext::commands::Command;

const ROW: Pixels = px(28.);
/// Ends within a row, which shows that there are more.
const HIGHEST: Pixels = px(300.);
const GAP: Pixels = px(4.);
const WIDTH: Pixels = px(240.);

pub struct Slash {
    /// Where the "/" is.
    start: usize,
    items: Vec<SlashItem>,
    /// Which of those that are found.
    chosen: usize,
    query: String,
    /// The "/" on the screen, once it's drawn.
    at: Option<Bounds<Pixels>>,
    scroll: ScrollHandle,
}

fn picture(icon: SlashIcon) -> IconName {
    match icon {
        SlashIcon::Text => IconName::Pilcrow,
        SlashIcon::Heading1 => IconName::Heading1,
        SlashIcon::Heading2 => IconName::Heading2,
        SlashIcon::Heading3 => IconName::Heading3,
        SlashIcon::Heading4 => IconName::Heading4,
        SlashIcon::BulletList => IconName::List,
        SlashIcon::OrderedList => IconName::ListOrdered,
        SlashIcon::Quote => IconName::TextQuote,
        SlashIcon::Code => IconName::SquareCode,
        SlashIcon::Line => IconName::Minus,
        SlashIcon::Media => IconName::Image,
        SlashIcon::Html => IconName::CodeXml,
        SlashIcon::Component => IconName::Component,
    }
}

impl RichText {
    /// Opens the menu if a "/" was just typed where a word could start.
    pub(super) fn open_slash(&mut self, cx: &mut Context<Self>) {
        let Some(start) = slash::opened(&self.state) else {
            return;
        };
        let holder = components::holder(&self.state.doc, start);
        self.slash = Some(Slash {
            start,
            items: self.host.slash_items(holder.as_deref()),
            chosen: 0,
            query: String::new(),
            at: None,
            scroll: ScrollHandle::new(),
        });
        self.follow_slash(cx);
    }

    /// Takes what's typed after the "/", or closes the menu when the caret
    /// isn't there anymore.
    pub(super) fn follow_slash(&mut self, cx: &mut Context<Self>) {
        let Some(slash) = &mut self.slash else {
            return;
        };
        match slash::query(&self.state, slash.start) {
            Some(query) if query != slash.query => {
                slash.query = query;
                slash.chosen = 0;
                slash.scroll.scroll_to_item(0);
            }
            Some(_) => {}
            None => self.slash = None,
        }
        cx.notify();
    }

    /// Keys for the menu, while it has something to choose. Returns whether
    /// that was it.
    pub(super) fn slash_key(&mut self, press: &Press, cx: &mut Context<Self>) -> bool {
        let Some(slash) = &mut self.slash else {
            return false;
        };
        let items = found(&slash.items, &slash.query);
        let count = items.len();
        if count == 0 {
            return false;
        }
        match press.key {
            "ArrowDown" => slash.chosen = (slash.chosen + 1) % count,
            "ArrowUp" => slash.chosen = (slash.chosen + count - 1) % count,
            "Enter" | "Tab" => {
                let item = items[slash.chosen.min(count - 1)].clone();
                self.pick_slash(item, cx);
                return true;
            }
            "Escape" => {
                self.slash = None;
                cx.notify();
                return true;
            }
            _ => return false,
        }
        slash.scroll.scroll_to_item(slash.chosen);
        cx.notify();
        true
    }

    fn pick_slash(&mut self, item: SlashItem, cx: &mut Context<Self>) {
        let Some(slash) = self.slash.take() else {
            return;
        };
        let typed = slash.start..self.state.selection.head;
        let remove = Command::DeleteRange {
            from: typed.start,
            to: typed.end,
        };
        match item.adds {
            Adds::Block(command) => {
                self.run_chain(&[remove, command], cx);
            }
            Adds::Media => {
                self.run(&remove, cx);
                cx.emit(RichTextEvent::InsertMedia);
            }
            Adds::Html => {
                self.run(&remove, cx);
                cx.emit(RichTextEvent::InsertHtml);
            }
            Adds::Component(component) => {
                let typed = slash::typed(&self.state, slash.start);
                let Some((place, whole)) = slash::block_place(&self.state, &typed) else {
                    return;
                };
                if !whole {
                    let (from, to) = (typed.start, typed.end);
                    self.run(&Command::DeleteRange { from, to }, cx);
                }
                cx.emit(RichTextEvent::AddComponent(AddComponent {
                    range: place,
                    component,
                }));
            }
        }
        cx.notify();
    }

    /// Follows the "/" on the screen. Runs once the text has its place.
    pub(super) fn settle_slash(&mut self, cx: &mut Context<Self>) {
        let Some(slash) = &mut self.slash else {
            return;
        };
        let at = self.boxes.caret(slash.start);
        if at.is_some() && at != slash.at {
            slash.at = at;
            notify_later(cx);
        }
    }

    pub(super) fn render_slash(&self, window: &Window, cx: &mut Context<Self>) -> Option<Deferred> {
        let slash = self.slash.as_ref()?;
        let at = slash.at?;
        let items = found(&slash.items, &slash.query);
        if items.is_empty() {
            return None;
        }
        // Above the line when there's no room below, never over it.
        let height = (ROW * items.len() as f32 + px(10.)).min(HIGHEST);
        let above = at.bottom() + GAP + height > window.viewport_size().height - px(8.);
        let (accent, muted) = (cx.theme().accent, cx.color(Token::TextMuted));
        let rows = items.into_iter().enumerate().map(|(index, item)| {
            let picked = item.clone();
            h_flex()
                .id(("slash", index))
                .flex_none()
                .h(ROW)
                .px_2()
                .gap_2()
                .rounded(cx.radius())
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .aria_selected(index == slash.chosen)
                .when(index == slash.chosen, |row| row.bg(accent))
                .hover(|row| row.bg(accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_slash(picked.clone(), cx);
                }))
                .child(Icon::new(picture(item.icon)).small().text_color(muted))
                .child(div().min_w_0().truncate().child(item.label.clone()))
        });
        let menu = v_flex()
            .id("slash-menu")
            .role(Role::Menu)
            .aria_label("Insert")
            .w(WIDTH)
            .max_h(HIGHEST)
            .overflow_y_scroll()
            .track_scroll(&slash.scroll)
            .p_1()
            .bg(cx.color(Token::ModalBackground))
            .text_color(cx.color(Token::TextNormal))
            .text_sm()
            .border_1()
            .border_color(cx.color(Token::BackgroundModifierBorder))
            .rounded(cx.radius())
            .shadow_md()
            .occlude()
            .cursor_default()
            // The caret stays where it is.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows);
        // Beside the editor may be the preview, which covers it on some systems.
        let editor = self.scroll.bounds().intersect(&self.bounds);
        let left = at.left().min(editor.right() - WIDTH).max(editor.left());
        let place = match above {
            true => anchored()
                .anchor(Anchor::BottomLeft)
                .position(point(left, at.top() - GAP)),
            false => anchored().position(point(left, at.bottom() + GAP)),
        };
        let place = place.snap_to_window_with_margin(px(8.));
        Some(deferred(place.child(menu)).with_priority(1))
    }
}

/// Draws again once this frame is done. Asking for that while the window is
/// drawn does nothing.
pub(super) fn notify_later(cx: &mut Context<RichText>) {
    let editor = cx.entity();
    cx.defer(move |cx| editor.update(cx, |_, cx| cx.notify()));
}
