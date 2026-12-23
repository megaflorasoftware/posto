//! The browser window drawn around the previewed page, after Safari's.

use super::WebPreview;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};

const TOOLBAR_HEIGHT: Pixels = px(40.);
const RADIUS: Pixels = px(10.);
const URL_WIDTH: Pixels = px(420.);
/// Close, minimize and zoom. They only make it look like a window.
const TRAFFIC_LIGHTS: [u32; 3] = [0xff5f57, 0xfebc2e, 0x28c840];

/// A window that fills its parent. `backdrop` is the color it lies on. It has no
/// shadow, because the corners drawn over the page would cut into it.
pub fn browser_window(
    toolbar: impl IntoElement,
    page: impl IntoElement,
    backdrop: Hsla,
    cx: &App,
) -> impl IntoElement {
    let border = cx.theme().border;
    v_flex()
        .relative()
        .size_full()
        .rounded_t(RADIUS)
        // A page that is always on top would cover rounded corners.
        .when(!WebPreview::ALWAYS_ON_TOP, |window| {
            window.rounded_b(RADIUS)
        })
        .border_1()
        .border_color(border)
        .bg(cx.theme().background)
        .child(toolbar)
        .child(div().flex_1().min_h_0().child(page))
        .when(!WebPreview::ALWAYS_ON_TOP, |window| {
            window.child(corners(backdrop, border))
        })
}

/// The page is a rectangle whatever it's in, so the window's corners go over it.
fn corners(backdrop: Hsla, border: Hsla) -> impl IntoElement {
    // As wide as the corners are round, so nothing of them is left uncovered.
    let around = RADIUS;
    div()
        .absolute()
        // Over the window's border as well.
        .inset(px(-1.))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset(-around)
                .rounded(RADIUS + around)
                .border(around)
                .border_color(backdrop),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(RADIUS)
                .border_1()
                .border_color(border),
        )
}

/// The window's toolbar: the page's address centered between `home` and
/// `refresh`, and `controls` at the end. The address is `route`, after `host`
/// if there is one.
pub fn browser_toolbar(
    home: impl IntoElement,
    refresh: impl IntoElement,
    host: Option<SharedString>,
    route: SharedString,
    controls: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    // Both sides grow alike, which keeps the address in the middle, but only
    // take what they need when there's little room.
    let side = |min_width| {
        h_flex()
            .flex_1()
            .flex_basis(px(0.))
            .flex_shrink_0()
            .min_w(px(min_width))
    };
    h_flex()
        .flex_none()
        .h(TOOLBAR_HEIGHT)
        .w_full()
        .px_3()
        .gap_2()
        .rounded_t(RADIUS - px(1.))
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .child(
            side(52.).child(h_flex().flex_none().gap_2().children(
                TRAFFIC_LIGHTS.map(|color| div().size_3().rounded_full().bg(rgb(color))),
            )),
        )
        .child(
            h_flex()
                .flex_shrink(1.)
                .min_w_0()
                .gap_1()
                .child(home)
                .child(
                    h_flex()
                        .flex_shrink(1.)
                        .min_w_0()
                        .w(URL_WIDTH)
                        .h(px(26.))
                        .px_2()
                        .justify_center()
                        .rounded(cx.theme().radius)
                        .bg(cx.theme().foreground.opacity(0.07))
                        .text_sm()
                        .children(host.map(|host| {
                            div()
                                .flex_none()
                                .text_color(cx.theme().muted_foreground)
                                .child(host)
                        }))
                        .child(div().min_w_0().truncate().child(route)),
                )
                .child(refresh),
        )
        .child(side(82.).justify_end().child(controls))
}
