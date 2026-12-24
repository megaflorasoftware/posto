use gpui_kit::component::{h_flex, ActiveTheme as _};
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
    let theme = cx.theme();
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
                    theme.border
                } else {
                    transparent_black()
                })
                .text_sm()
                .cursor_pointer()
                .when(active, |tab| tab.bg(theme.background))
                .when(!active, |tab| {
                    tab.text_color(theme.muted_foreground)
                        .hover(|tab| tab.text_color(theme.foreground))
                })
                .child(tab.label)
                .on_click(move |_, window, cx| on_select(&tab.value, window, cx))
        }))
}
