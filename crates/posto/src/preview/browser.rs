//! The toolbar over the previewed page, after Safari's.

use crate::theme::{ActiveColors as _, Token, RADIUS};
use crate::ui::pane_toolbar;
use gpui_kit::component::h_flex;
use gpui_kit::{prelude::*, *};

const URL_WIDTH: Pixels = px(420.);

/// What's in the toolbar, from start to end.
pub struct BrowserToolbar {
    pub views: AnyElement,
    pub home: AnyElement,
    /// Comes before `route`, in the same field.
    pub host: Option<SharedString>,
    pub route: SharedString,
    pub refresh: AnyElement,
    pub devices: AnyElement,
}

impl BrowserToolbar {
    pub fn render(self, cx: &App) -> impl IntoElement {
        let address = h_flex()
            .flex_shrink(1.)
            .min_w_0()
            .gap_1()
            .child(self.home)
            .child(
                h_flex()
                    .flex_shrink(1.)
                    .min_w_0()
                    .w(URL_WIDTH)
                    .h(px(26.))
                    .px_2()
                    .justify_center()
                    .rounded(RADIUS)
                    .bg(cx.color(Token::BackgroundModifierHover))
                    .text_sm()
                    .children(self.host.map(|host| {
                        div()
                            .flex_none()
                            .text_color(cx.color(Token::TextMuted))
                            .child(host)
                    }))
                    .child(div().min_w_0().truncate().child(self.route)),
            )
            .child(self.refresh);
        pane_toolbar(self.views, address, self.devices, cx)
    }
}
