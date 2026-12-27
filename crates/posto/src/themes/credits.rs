//! Whose the themes are that come with Posto, as their license asks to say.

use crate::theme::{self, ActiveColors as _, Token};
use gpui_kit::component::link::Link;
use gpui_kit::component::{v_flex, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::theme::LICENSE;

pub const TITLE: &str = "Theme Credits";
const ABOUT: &str = "These themes come with Posto under the MIT license.";

pub fn open(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, |dialog, _, cx| {
        let muted = cx.color(Token::TextMuted);
        let themes = theme::all(cx).iter().filter_map(|theme| {
            let (source, copyright) = (theme.source.as_ref()?, theme.copyright.clone()?);
            let link = Link::new(SharedString::from(format!("credit-{}", theme.id)))
                .href(format!("https://github.com/{source}"))
                .child(theme.name.clone());
            Some(
                v_flex()
                    .child(div().font_weight(FontWeight::MEDIUM).child(link))
                    .child(div().text_xs().text_color(muted).child(copyright)),
            )
        });
        dialog.title(TITLE).w(px(480.)).child(
            v_flex()
                .id("theme-credits-text")
                .max_h(px(440.))
                .overflow_y_scroll()
                .pb_2()
                .gap_3()
                .text_sm()
                .child(ABOUT)
                .children(themes.collect::<Vec<_>>())
                .children(LICENSE.split("\n\n").map(|paragraph| {
                    // Its lines are broken for reading it as a file.
                    let paragraph = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
                    div().text_xs().text_color(muted).child(paragraph)
                })),
        )
    });
}
