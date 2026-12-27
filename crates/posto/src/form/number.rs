//! A number field with up and down buttons, as Mantine's `NumberInput` had:
//! the arrow keys and the buttons step by one, within the field's `min` and
//! `max`.

use crate::theme::{hsla, ActiveColors as _, Part, Token};
use crate::ui::ThemedField as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::NumberInput;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, Size, StyleSized as _};
use gpui_kit::{prelude::*, *};

/// The field around `input`, whose state carries the step and the bounds.
pub fn number_field(
    input: &Entity<InputState>,
    label: SharedString,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = input.focus_handle(cx).is_focused(window) && !disabled;
    let (hover, pressed) = (
        cx.color(Token::BackgroundModifierBorderHover).opacity(0.4),
        cx.color(Token::BackgroundModifierBorderHover).opacity(0.6),
    );
    let own = cx.look(Part::Input).color;
    let foreground = own.map_or(cx.color(Token::TextNormal), hsla);
    let faded = match own {
        Some(_) => foreground.opacity(0.5),
        None => cx.color(Token::TextFaint),
    };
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
        .input_h(Size::Medium)
        .overflow_hidden()
        .rounded(cx.radius())
        .border_1()
        .border_color(if focused {
            cx.color(Token::BackgroundModifierBorderFocus)
        } else {
            cx.theme().input
        })
        .bg(cx.theme().input_background())
        .themed(cx)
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
                        .appearance(false)
                        .disabled(disabled)
                        .text_color(foreground)
                        .h_full(),
                ),
        )
}
