//! Find in the body: a row under the formatting toolbar.

use super::body::BodyEditor;
use crate::theme::{ActiveColors as _, Token};
use crate::ui::{icon_button, ThemedField as _};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, Disableable as _, Icon, Sizable as _};
use gpui_kit::{prelude::*, *};

pub const FIND_HEIGHT: Pixels = px(40.);

pub struct FindBar {
    input: Entity<InputState>,
}

/// "3 of 12", for the match that is in view.
fn summary(query: &str, (current, count): (Option<usize>, usize)) -> Option<String> {
    match (current, count) {
        _ if query.is_empty() => None,
        (_, 0) => Some("No matches".to_string()),
        (Some(current), count) => Some(format!("{} of {count}", current + 1)),
        (None, 1) => Some("1 match".to_string()),
        (None, count) => Some(format!("{count} matches")),
    }
}

impl BodyEditor {
    /// Opens the find bar, or goes back to it, with the selected text if it's
    /// within one line.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.rich.read(cx).state();
        let selection = state.selection;
        let selected = Some(selection)
            .filter(|selection| selection.is_text() && !selection.empty())
            .map(|selection| {
                let (from, to) = (selection.from(), selection.to());
                state.doc.text_between(from, to, Some("\n"), Some("\n"))
            })
            .filter(|text| !text.is_empty() && !text.contains('\n'));
        let input = match &self.find {
            Some(bar) => bar.input.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in body"));
                cx.subscribe_in(&input, window, |this, input, event, _, cx| match event {
                    InputEvent::Change => {
                        let query = input.read(cx).value().to_string();
                        this.rich.update(cx, |rich, cx| rich.find(&query, cx));
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => this.find_next(!shift, cx),
                    _ => {}
                })
                .detach();
                self.find = Some(FindBar {
                    input: input.clone(),
                });
                input
            }
        };
        input.update(cx, |input, cx| {
            if let Some(selected) = &selected {
                input.set_value(selected.clone(), window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let query = input.read(cx).value().to_string();
        self.rich.update(cx, |rich, cx| rich.find(&query, cx));
        cx.notify();
    }

    /// Goes to the next match, or the one before, opening the bar if need be.
    pub fn find_again(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_some() {
            self.find_next(forward, cx);
        } else {
            self.find(window, cx);
        }
    }

    fn find_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.rich.update(cx, |rich, cx| rich.find_next(forward, cx));
        cx.notify();
    }

    /// Closes the bar. Coming from it, the match in view is selected, to edit
    /// right away; from the text, the caret stays.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.take() else { return };
        let searching = bar.input.focus_handle(cx).is_focused(window);
        self.rich.update(cx, |rich, cx| {
            rich.close_find(searching, cx);
            rich.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let bar = self.find.as_ref()?;
        let status = self.rich.read(cx).find_status();
        let summary = summary(&bar.input.read(cx).value(), status);
        let step = |id, icon, label, forward| {
            icon_button(id, icon, label)
                .tab_stop(false)
                .disabled(status.1 == 0)
                .on_click(cx.listener(move |this, _, _, cx| this.find_next(forward, cx)))
        };
        let steps = [
            step(
                "find-previous",
                IconName::ChevronUp,
                "Previous match",
                false,
            ),
            step("find-next", IconName::ChevronDown, "Next match", true),
        ];
        Some(
            h_flex()
                .id("find-bar")
                .role(Role::Search)
                .aria_label("Find in body")
                .h(FIND_HEIGHT)
                .w_full()
                .px_3()
                .gap_1()
                .bg(cx.color(Token::BackgroundPrimary))
                .border_b_1()
                .border_color(cx.color(Token::BackgroundModifierBorder))
                .block_mouse_except_scroll()
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.close_find(window, cx)))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&bar.input)
                            .themed(cx)
                            .prefix(Icon::new(IconName::Search).small())
                            .aria_label("Find in body"),
                    ),
                )
                .children(summary.map(|summary| {
                    div()
                        .flex_none()
                        .px_1()
                        .text_xs()
                        .text_color(cx.color(Token::TextMuted))
                        .child(summary)
                }))
                .children(steps)
                .child(
                    icon_button("close-find", IconName::X, "Close find")
                        .tab_stop(false)
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn counts_matches() {
        assert_eq!(summary("", (None, 0)), None);
        assert_eq!(summary("a", (None, 0)).unwrap(), "No matches");
        assert_eq!(summary("a", (Some(0), 1)).unwrap(), "1 of 1");
        assert_eq!(summary("a", (Some(2), 12)).unwrap(), "3 of 12");
    }
}
