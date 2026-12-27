//! The menu that "/" opens in the text, to turn a block into another kind or
//! to add a component.

use super::{AddComponent, RichText, RichTextEvent};
use crate::rich_text::keys::Press;
use crate::theme::{ActiveColors as _, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};
use posto_core::project::adapter::ComponentRef;
use posto_richtext::commands::Command;
use posto_richtext::model::{MarkKind, NodeKind};
use std::ops::Range;

const ROW: Pixels = px(28.);
/// Ends within a row, which shows that there are more.
const HIGHEST: Pixels = px(300.);
const GAP: Pixels = px(4.);
const WIDTH: Pixels = px(240.);

#[derive(Clone, Debug)]
pub struct SlashItem {
    pub label: SharedString,
    /// What else finds it.
    pub words: &'static str,
    pub icon: IconName,
    pub adds: Adds,
}

#[derive(Clone, Debug)]
pub enum Adds {
    /// Turns the block into another kind.
    Block(Command),
    Component(ComponentRef),
    Media,
    Html,
}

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

/// The items for a search, best first: those that start with it, then those
/// with a word that does, then those that have it anywhere.
fn found<'a>(items: &'a [SlashItem], query: &str) -> Vec<&'a SlashItem> {
    let query = query.trim().to_lowercase();
    let rank = |item: &SlashItem| {
        let label = item.label.to_lowercase();
        let mut words = label.split_whitespace().chain(item.words.split(' '));
        if label.starts_with(&query) {
            Some(0)
        } else if words.any(|word| word.starts_with(&query)) {
            Some(1)
        } else {
            label.contains(&query).then_some(2)
        }
    };
    let ranked = items.iter().filter_map(|item| Some((rank(item)?, item)));
    let mut ranked: Vec<_> = ranked.collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, item)| item).collect()
}

impl RichText {
    /// Opens the menu if a "/" was just typed where a word could start.
    pub(super) fn open_slash(&mut self, cx: &mut Context<Self>) {
        let selection = self.state.selection;
        let doc = &self.state.doc;
        let (Ok(head), true) = (doc.resolve(selection.head), selection.empty()) else {
            return;
        };
        let Some(start) = selection.head.checked_sub(1) else {
            return;
        };
        let parent = head.parent();
        let takes = matches!(parent.kind, NodeKind::Paragraph | NodeKind::Heading);
        let code = head.marks().iter().any(|mark| mark.kind == MarkKind::Code);
        if !takes || code || start < head.start(head.depth()) {
            return;
        }
        let before = doc.text_between(head.start(head.depth()), start, None, Some("\u{FFFC}"));
        if before.ends_with(|last: char| !last.is_whitespace()) {
            return;
        }
        let holder = self.holder(start);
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
        let (doc, selection) = (&self.state.doc, self.state.selection);
        let text = (selection.is_text() && selection.empty() && selection.head > slash.start)
            .then(|| {
                let from = doc.resolve(slash.start).ok()?;
                let within =
                    selection.head <= from.end(from.depth()) && from.parent().is_textblock();
                within
                    .then(|| doc.text_between(slash.start, selection.head, None, Some("\u{FFFC}")))
            })
            .flatten();
        let query = text.as_deref().and_then(|text| text.strip_prefix('/'));
        match query.filter(|query| !query.starts_with(char::is_whitespace)) {
            Some(query) if query != slash.query => {
                slash.query = query.to_string();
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
                // The space before the "/" was only there to type it.
                let before = typed.start.saturating_sub(1);
                let doc = &self.state.doc;
                let spaced = doc.text_between(before, typed.start, None, None) == " ";
                let typed = if spaced { before } else { typed.start }..typed.end;
                let Some((place, whole)) = self.block_place(&typed) else {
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

    /// Where a component goes that's typed for in this range: instead of its
    /// paragraph when there's nothing else in that, which the second value
    /// says, and else after it.
    fn block_place(&self, typed: &Range<usize>) -> Option<(Range<usize>, bool)> {
        let resolved = self.state.doc.resolve(typed.start).ok()?;
        let component = NodeKind::MdxComponent;
        let depth = resolved.depth();
        let alone = resolved.parent().content_size() == typed.len();
        (1..=depth).rev().find_map(|at| {
            let index = resolved.index(at - 1);
            let parent = resolved.node(at - 1);
            let whole = alone && at == depth;
            let from = if whole { index } else { index + 1 };
            let fits = parent.can_replace_with(from, index + 1, component, None);
            // What's typed goes first, unless it makes way.
            let end = resolved.after(at);
            let place = match whole {
                true => resolved.before(at)..end,
                false => end - typed.len()..end - typed.len(),
            };
            fits.then_some((place, whole))
        })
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
                .rounded(cx.radius_row())
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .aria_selected(index == slash.chosen)
                .when(index == slash.chosen, |row| row.bg(accent))
                .hover(|row| row.bg(accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_slash(picked.clone(), cx);
                }))
                .child(Icon::new(item.icon).small().text_color(muted))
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

#[cfg(test)]
mod tests {
    use super::{found, Adds, SlashItem};
    use gpui_kit::assets::IconName;

    fn labels(query: &str) -> Vec<String> {
        let item = |label: &'static str, words| SlashItem {
            label: label.into(),
            words,
            icon: IconName::Blocks,
            adds: Adds::Media,
        };
        let items = [
            item("Heading 1", "h1 title"),
            item("Quote", "blockquote"),
            item("PullQuote", ""),
            item("Code block", "```"),
        ];
        let found = found(&items, query);
        found
            .into_iter()
            .map(|item| item.label.to_string())
            .collect()
    }

    #[test]
    fn finds_by_label_and_other_words() {
        assert_eq!(labels("").len(), 4);
        assert_eq!(labels("h1"), ["Heading 1"]);
        assert_eq!(labels("heading 1"), ["Heading 1"]);
        // What starts with it comes before what has it in the middle.
        assert_eq!(labels("quo"), ["Quote", "PullQuote"]);
        assert_eq!(labels("BLOCK"), ["Quote", "Code block"]);
        assert!(labels("nothing").is_empty());
    }
}
