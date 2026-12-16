//! The square that shows a field's image and changes it.

use crate::media::MediaDrag;
use crate::rich_text::DraggedNode;
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{prelude::*, *};
use posto_engine::media::media_browser::{accepts_media_drop, MediaDropCategory};
use std::rc::Rc;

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

/// Lets a single image be dropped here, from the media sidebar or the body.
pub fn takes_image(
    button: Stateful<Div>,
    accepts: impl Fn(&MediaDrag) -> bool + 'static,
    on_drop: impl Fn(&MediaDrag, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let primary = cx.theme().primary;
    let highlight =
        move |button: StyleRefinement| button.border_color(primary).bg(primary.opacity(0.18));
    let on_drop = Rc::new(on_drop);
    button
        .can_drop(move |dragged, _, _| {
            let image = match dragged.downcast_ref::<DraggedNode>() {
                Some(node) => node.image.as_ref(),
                None => dragged.downcast_ref::<MediaDrag>(),
            };
            image.is_some_and(|drag| {
                accepts_media_drop(&drag.selection, MediaDropCategory::SingleImage) && accepts(drag)
            })
        })
        .drag_over::<MediaDrag>(move |button, _, _, _| highlight(button))
        .drag_over::<DraggedNode>(move |button, _, _, _| highlight(button))
        .on_drop({
            let on_drop = on_drop.clone();
            move |drag: &MediaDrag, window, cx| {
                cx.stop_propagation();
                on_drop(drag, window, cx);
            }
        })
        .on_drop(move |node: &DraggedNode, window, cx| {
            if let Some(image) = &node.image {
                cx.stop_propagation();
                on_drop(image, window, cx);
            }
        })
}
