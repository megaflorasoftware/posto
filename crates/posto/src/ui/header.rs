use crate::app::OWN_TITLE_BAR;
use crate::theme::HEADER_HEIGHT;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{prelude::*, *};

/// A pane's header row. On a Mac the headers are together the window's title
/// bar.
pub fn header(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    title_bar(id)
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(HEADER_HEIGHT)
        .w_full()
        .px_2()
        .gap_1p5()
        .border_b_1()
        .border_color(cx.theme().border)
}

/// Part of the window's title bar, where the window has none of its own:
/// dragging an empty part moves the window and double-clicking zooms it.
pub fn title_bar(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).when(OWN_TITLE_BAR, |bar| {
        bar.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
    })
}

/// The title that fills the space between a header's controls.
pub fn header_title(title: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .child(title.into())
}

/// A text button sized for a header.
pub fn header_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).label(label).small().compact()
}
