//! Whose a theme is. Those that come with Posto are under a license that asks to
//! say so, and to show it.

use crate::theme::{self, ActiveColors as _, Token};
use gpui_kit::component::link::Link;
use gpui_kit::component::{v_flex, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::theme::{ThemeFile, LICENSE};

const ELSEWHERE: &str = "Its license is in its repository.";

/// There's nothing to say about Posto's own.
pub fn has_any(theme: &ThemeFile) -> bool {
    repository(theme).is_some()
}

fn repository(theme: &ThemeFile) -> Option<&str> {
    let imported = theme::is_imported(&theme.id).then_some(&theme.id);
    theme.source.as_ref().or(imported).map(String::as_str)
}

pub fn open(theme: ThemeFile, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.color(Token::TextMuted);
        let link = repository(&theme).map(|repository| {
            Link::new("theme-repository")
                .href(format!("https://github.com/{repository}"))
                .child(format!("github.com/{repository}"))
        });
        // Its lines are broken for reading it as a file.
        let unbroken = |paragraph: &str| paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
        let license: Vec<_> = match &theme.copyright {
            Some(copyright) => ["MIT License".to_string(), copyright.clone()]
                .into_iter()
                .chain(LICENSE.split("\n\n").map(unbroken))
                .collect(),
            None => vec![ELSEWHERE.to_string()],
        };
        dialog.title(theme.name.clone()).w(px(440.)).child(
            v_flex()
                .id("theme-license")
                .max_h(px(440.))
                .overflow_y_scroll()
                .pb_2()
                .gap_3()
                .text_sm()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(format!("by {}", theme.author))
                        .children(link),
                )
                .children(
                    license
                        .into_iter()
                        .map(|paragraph| div().text_xs().text_color(muted).child(paragraph)),
                ),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::repository;
    use posto_engine::theme::bundled;

    #[test]
    fn says_where_a_theme_is_from() {
        let mut themes = bundled();
        assert_eq!(repository(&themes[0]), None);
        assert_eq!(repository(&themes[1]), Some("catppuccin/obsidian"));
        let mut imported = themes.remove(1);
        imported.id = "someone/night".to_string();
        imported.source = None;
        assert_eq!(repository(&imported), Some("someone/night"));
    }
}
