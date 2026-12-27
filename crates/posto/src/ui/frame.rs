//! The frame each of the window's main panes has: a border and a toolbar.

use crate::theme::{ActiveColors as _, Token};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{prelude::*, *};

const TOOLBAR_HEIGHT: Pixels = px(40.);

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
    let border = cx.color(Token::BackgroundModifierBorder);
    v_flex()
        .relative()
        .size_full()
        .rounded_t(cx.radius_large())
        .when(round_bottom, |frame| frame.rounded_b(cx.radius_large()))
        .border_1()
        .border_color(border)
        .bg(cx.color(Token::BackgroundPrimary))
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(content),
        )
        .when(round_bottom, |frame| {
            frame.child(corners(backdrop, border, cx.radius_large()))
        })
}

/// The content is a rectangle whatever it's in, so the corners go over it.
fn corners(backdrop: Hsla, border: Hsla, radius: Pixels) -> impl IntoElement {
    // As wide as the corners are round, so nothing of them is left uncovered.
    let around = radius;
    div()
        .absolute()
        // Over the frame's border as well.
        .inset(px(-1.))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset(-around)
                .rounded(radius + around)
                .border(around)
                .border_color(backdrop),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .border_1()
                .border_color(border),
        )
}

/// Of what's inside a border around it, which is a pixel wide.
pub fn inner_radius(cx: &App) -> Pixels {
    (cx.radius_large() - px(1.)).max(px(0.))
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
        .rounded_t(inner_radius(cx))
        .border_b_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .bg(cx.color(Token::BackgroundPrimaryAlt))
        .child(side().child(start))
        .child(middle)
        .child(side().justify_end().child(end))
}
