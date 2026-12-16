use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::{prelude::*, *};

/// A borderless icon button with a tooltip that also names it for VoiceOver.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .with_size(px(26.))
        .size(px(26.))
        .p_0()
        // Not as its `icon`, which the button would draw at its own size.
        .child(Icon::new(icon).with_size(px(16.)))
        .accessibility_label(label.clone())
        .tooltip(label)
}

/// An icon button that stays tinted while `on`.
pub fn icon_toggle(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    icon_button(id, icon, label)
        .selected(on)
        .toggled(on)
        .when(on, |button| {
            button
                .bg(cx.theme().primary.opacity(0.14))
                .text_color(cx.theme().link)
        })
}
