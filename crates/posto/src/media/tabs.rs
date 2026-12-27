use crate::theme::{ActiveColors as _, Token};
use gpui_kit::component::h_flex;
use gpui_kit::{prelude::*, *};
use posto_engine::media::media_browser::MediaTab;
use std::rc::Rc;

/// The libraries and folders to choose between.
pub fn tabs(
    tabs: Vec<MediaTab>,
    selected: &str,
    on_select: impl Fn(&str, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let on_select = Rc::new(on_select);
    h_flex()
        .id("media-tabs")
        .role(Role::TabList)
        .w_full()
        .flex_none()
        .gap_1()
        .overflow_x_scroll()
        .children(tabs.into_iter().map(|tab| {
            let active = tab.value == selected;
            let on_select = on_select.clone();
            div()
                .id(SharedString::from(format!("media-tab-{}", tab.value)))
                .role(Role::Tab)
                .aria_label(tab.label.clone())
                .aria_selected(active)
                .flex_none()
                .px_2p5()
                .py_0p5()
                .rounded_full()
                .border_1()
                .border_color(if active {
                    cx.color(Token::BackgroundModifierBorder)
                } else {
                    transparent_black()
                })
                .text_sm()
                .cursor_pointer()
                .when(active, |tab| tab.bg(cx.color(Token::BackgroundPrimary)))
                .when(!active, |tab| {
                    tab.text_color(cx.color(Token::TextMuted))
                        .hover(|tab| tab.text_color(cx.color(Token::TextNormal)))
                })
                .child(tab.label)
                .on_click(move |_, window, cx| on_select(&tab.value, window, cx))
        }))
}
