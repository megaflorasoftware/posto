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
    sized(id, icon, label, px(26.), px(16.))
}

fn sized(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    size: Pixels,
    icon_size: Pixels,
) -> Button {
    let label = label.into();
    Button::new(id)
        .ghost()
        .with_size(size)
        .size(size)
        .p_0()
        // Not as its `icon`, which the button would draw at its own size.
        .child(Icon::new(icon).with_size(icon_size))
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
    tinted(icon_button(id, icon, label), on, cx)
}

/// An [`icon_toggle`] for the window's main tabs.
pub fn large_icon_toggle(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Button {
    tinted(sized(id, icon, label, px(36.), px(20.)), on, cx)
}

fn tinted(button: Button, on: bool, cx: &App) -> Button {
    button.selected(on).toggled(on).when(on, |button| {
        button
            .bg(cx.theme().primary.opacity(0.14))
            .text_color(cx.theme().link)
    })
}
