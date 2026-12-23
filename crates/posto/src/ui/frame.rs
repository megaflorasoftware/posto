//! The frame each of the window's main panes has: a border and a toolbar.

use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::{prelude::*, *};

const TOOLBAR_HEIGHT: Pixels = px(40.);
const RADIUS: Pixels = px(10.);

/// A framed pane that fills its parent. `backdrop` is the color it lies on. It
/// has no shadow, because the corners drawn over the content would cut into it.
/// Without `round_bottom`, for content that would cover them, the lower corners
/// are square.
pub fn pane_frame(
    toolbar: impl IntoElement,
    content: impl IntoElement,
    backdrop: Hsla,
    round_bottom: bool,
    cx: &App,
) -> impl IntoElement {
    let border = cx.theme().border;
    v_flex()
        .relative()
        .size_full()
        .rounded_t(RADIUS)
        .when(round_bottom, |frame| frame.rounded_b(RADIUS))
        .border_1()
        .border_color(border)
        .bg(cx.theme().background)
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(content),
        )
        .when(round_bottom, |frame| frame.child(corners(backdrop, border)))
}

/// The content is a rectangle whatever it's in, so the corners go over it.
fn corners(backdrop: Hsla, border: Hsla) -> impl IntoElement {
    // As wide as the corners are round, so nothing of them is left uncovered.
    let around = RADIUS;
    div()
        .absolute()
        // Over the frame's border as well.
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

/// A frame's toolbar, with `middle` centered between what's at the two ends.
pub fn pane_toolbar(
    start: impl IntoElement,
    middle: impl IntoElement,
    end: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    // Both sides grow alike, which keeps the middle in the middle.
    let side = || h_flex().flex_1().flex_basis(px(0.)).flex_shrink_0();
    h_flex()
        .flex_none()
        .h(TOOLBAR_HEIGHT)
        .w_full()
        .px_2()
        .gap_2()
        .rounded_t(RADIUS - px(1.))
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
        .child(side().child(start))
        .child(middle)
        .child(side().justify_end().child(end))
}
