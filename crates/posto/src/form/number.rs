//! A number field with up and down buttons, as Mantine's `NumberInput` had:
//! the arrow keys and the buttons step by one, within the field's `min` and
//! `max`.

use gpui_kit::assets::IconName;
use gpui_kit::base::NumberInput;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, StyleSized as _};
use gpui_kit::{prelude::*, *};

/// The field around `input`, whose state carries the step and the bounds.
pub fn number_field(
    input: &Entity<InputState>,
    label: SharedString,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let focused = input.focus_handle(cx).is_focused(window) && !disabled;
    let (hover, pressed) = (theme.input.opacity(0.4), theme.input.opacity(0.6));
    let (foreground, faded) = (
        theme.secondary_foreground,
        theme.muted_foreground.opacity(0.5),
    );
    let step = move |icon: IconName, label: &'static str| {
        move |button: gpui_kit::base::Button| {
            button
                .accessibility_label(label)
                .flex()
                .items_center()
                .justify_center()
                .w(px(18.))
                .text_color(foreground)
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
                .styles(move |styles| styles.disabled(move |style| style.text_color(faded)))
                .child(Icon::new(icon).size(px(10.)))
        }
    };
    div()
        .flex_1()
        .input_h(Size::Small)
        .overflow_hidden()
        .rounded(theme.radius)
        .border_1()
        .border_color(if focused { theme.ring } else { theme.input })
        .bg(theme.input_background())
        .when(disabled, |field| field.opacity(0.5))
        .child(
            NumberInput::new(input)
                .controls_right()
                .disabled(disabled)
                .accessibility_label(label)
                .size_full()
                .increment_button(step(IconName::ChevronUp, "Increment"))
                .decrement_button(step(IconName::ChevronDown, "Decrement"))
                .input(
                    Input::new(input)
                        .small()
                        .appearance(false)
                        .disabled(disabled)
                        .h_full(),
                ),
        )
}
