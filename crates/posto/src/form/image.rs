//! The square that shows a field's image and changes it.

use crate::media::MediaDrag;
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{prelude::*, *};
use posto_engine::media::media_browser::{accepts_media_drop, MediaDropCategory};

pub fn image_button(
    id: SharedString,
    thumbnail: Thumbnail,
    empty: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id.clone())
        .group(id.clone())
        .role(Role::Button)
        .aria_label(if empty {
            "Choose image"
        } else {
            "Change image"
        })
        .focusable()
        .tab_index(0)
        .relative()
        .size(px(128.))
        .flex_none()
        .overflow_hidden()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .focus_visible(|image| image.border_color(theme.ring))
        .child(thumbnail)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(black().opacity(0.45))
                .text_color(white())
                .invisible()
                .group_hover(id, |cover| cover.visible())
                .child(Icon::new(IconName::Pencil)),
        )
}

/// Lets a single image be dropped here from the media sidebar.
pub fn takes_image(
    button: Stateful<Div>,
    accepts: impl Fn(&MediaDrag) -> bool + 'static,
    on_drop: impl Fn(&MediaDrag, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let primary = cx.theme().primary;
    button
        .can_drop(move |dragged, _, _| {
            dragged.downcast_ref::<MediaDrag>().is_some_and(|drag| {
                accepts_media_drop(&drag.selection, MediaDropCategory::SingleImage) && accepts(drag)
            })
        })
        .drag_over::<MediaDrag>(move |button, _, _, _| {
            button.border_color(primary).bg(primary.opacity(0.18))
        })
        .on_drop(move |drag: &MediaDrag, window, cx| {
            cx.stop_propagation();
            on_drop(drag, window, cx);
        })
}
