//! Whose a theme is, and what one may do with it.

use super::import::fetch_license;
use super::report;
use crate::backend::run;
use crate::theme::{self, ActiveColors as _, Token};
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::link::Link;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{v_flex, Sizable as _, WindowExt as _};
use gpui_kit::{prelude::*, *};
use posto_engine::theme::ThemeFile;

const NO_LICENSE: &str = "No license file found.";

/// There's nothing to say about Posto's own.
pub fn has_any(theme: &ThemeFile) -> bool {
    repository(theme).is_some()
}

fn repository(theme: &ThemeFile) -> Option<&str> {
    let imported = theme::is_imported(&theme.id).then_some(&theme.id);
    theme.source.as_ref().or(imported).map(String::as_str)
}

pub fn open(theme: ThemeFile, window: &mut Window, cx: &mut App) {
    let name = theme.name.clone();
    let view = cx.new(|cx| Credits::new(theme, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.title(name.clone()).w(px(440.)).child(view.clone())
    });
}

struct Credits {
    theme: ThemeFile,
    /// Why its license can't be shown.
    error: Option<SharedString>,
}

impl Credits {
    fn new(theme: ThemeFile, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut credits = Self { theme, error: None };
        if credits.theme.license().is_none() {
            credits.load(window, cx);
        }
        credits
    }

    /// Gets the license of a theme that was imported without, and keeps it.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let id = self.theme.id.clone();
        let license = run(cx, {
            let id = id.clone();
            move |_| fetch_license(&id)
        });
        cx.spawn_in(window, async move |this, cx| {
            let license = license.await;
            this.update_in(cx, |this, window, cx| {
                match license {
                    Ok(license) => {
                        this.theme.license = Some(license.clone());
                        let saved = theme::set_license(&id, license, cx);
                        report(saved, window, cx);
                    }
                    Err(error) => {
                        let message = format!("Could not get the license. {error}");
                        this.error = Some(message.into());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn render_license(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(error) = &self.error {
            let retry = cx.listener(|this, _: &ClickEvent, window, cx| this.load(window, cx));
            return vec![
                Alert::error("license-error", error.clone()).into_any_element(),
                Button::new("retry-license")
                    .outline()
                    .small()
                    .label("Try Again")
                    .on_click(retry)
                    .into_any_element(),
            ];
        }
        let muted = cx.color(Token::TextMuted);
        let paragraph = |text: String| {
            div()
                .text_xs()
                .text_color(muted)
                .child(text)
                .into_any_element()
        };
        match self.theme.license() {
            None => vec![Spinner::new().small().into_any_element()],
            Some(license) if license.is_empty() => vec![paragraph(NO_LICENSE.to_string())],
            Some(license) => license.into_iter().map(paragraph).collect(),
        }
    }
}

impl Render for Credits {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let link = repository(&self.theme).map(|repository| {
            Link::new("theme-repository")
                .href(format!("https://github.com/{repository}"))
                .child(format!("github.com/{repository}"))
        });
        v_flex()
            .id("theme-credits")
            .max_h(px(440.))
            .overflow_y_scroll()
            .pb_2()
            .gap_3()
            .text_sm()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(format!("by {}", self.theme.author))
                    .children(link),
            )
            .children(self.render_license(cx))
    }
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
