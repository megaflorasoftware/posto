use crate::theme::{ActiveColors as _, Token};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _};
use gpui_kit::{prelude::*, *};

/// A borderless icon button with a tooltip that also names it for VoiceOver.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    // Not as the button's `icon`, which it would draw at its own size.
    plain_button(id, label).child(Icon::new(icon).with_size(ICON))
}

/// The size of an [`icon_button`]'s icon.
pub const ICON: Pixels = px(16.);

/// An [`icon_button`] without its icon, for something else in its place.
pub fn plain_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    quiet_button(id, label.clone()).tooltip(label)
}

/// A [`plain_button`] without a tooltip, for one that shows more on hover.
pub fn quiet_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .ghost()
        .with_size(px(26.))
        .size(px(26.))
        .p_0()
        .accessibility_label(label)
}

/// An icon button that stays tinted while `on`.
pub fn icon_toggle(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    tinted(icon_button(id, icon, label), on, cx)
}

fn tinted(button: Button, on: bool, cx: &App) -> Button {
    button.selected(on).toggled(on).when(on, |button| {
        button
            .bg(cx.color(Token::BackgroundModifierActiveHover))
            .text_color(cx.color(Token::IconColorActive))
    })
}

/// A button of the strips at the window's edges: muted unless it's `on`.
pub fn strip_button(button: Button, on: bool, cx: &App) -> Button {
    tinted(button.text_color(cx.color(Token::TextMuted)), on, cx)
}
