//! The square that shows a field's image and changes it.

use crate::media::MediaDrag;
use crate::rich_text::DraggedNode;
use crate::theme::{ActiveColors as _, Token, RADIUS};
use crate::ui::Thumbnail;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::{prelude::*, *};
use posto_engine::media::media_browser::{accepts_media_drop, MediaDropCategory};
use std::rc::Rc;

pub fn image_button(
    id: SharedString,
    thumbnail: Thumbnail,
    empty: bool,
    cx: &App,
) -> Stateful<Div> {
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
        .rounded(RADIUS)
        .border_1()
        .border_color(cx.color(Token::BackgroundModifierBorder))
        .bg(cx.color(Token::BackgroundPrimaryAlt))
        .focus_visible(|image| image.border_color(cx.color(Token::BackgroundModifierBorderFocus)))
        .child(thumbnail)
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(cx.color(Token::BackgroundModifierMessage))
                .text_color(cx.color_on(Token::BackgroundModifierMessage))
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
    let (primary, chosen) = (
        cx.color(Token::InteractiveAccent),
        cx.color(Token::BackgroundModifierActiveHover),
    );
    let highlight = move |button: StyleRefinement| button.border_color(primary).bg(chosen);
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
