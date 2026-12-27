use crate::app::OWN_TITLE_BAR;
use crate::theme::{ActiveColors as _, Token, HEADER_HEIGHT};
use gpui_kit::component::h_flex;
use gpui_kit::{prelude::*, *};

/// A pane's header row. On a Mac the headers are together the window's title
/// bar: dragging an empty part moves the window and double-clicking zooms it.
pub fn header(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .h(HEADER_HEIGHT)
        .w_full()
        .px_2()
        .gap_1p5()
        .border_b_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .when(OWN_TITLE_BAR, |header| {
            header
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(MouseButton::Left, |event, window, _| {
                    if event.click_count == 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                })
        })
}
