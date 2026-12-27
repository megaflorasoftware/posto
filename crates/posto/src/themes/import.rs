//! Turns an Obsidian theme on GitHub into one of Posto's.

use crate::backend::run;
use crate::preview::ask_page;
use gpui_kit::AsyncWindowContext;
use posto_backend::{block_on, themes};
use posto_engine::theme::community::{stylesheet_urls, CommunityTheme};
use posto_engine::theme::reader::{question, read_answer, sides, Sides, PAGE};
use posto_engine::theme::ThemeFile;

const NO_THEME: &str = "There's no Obsidian theme in this repository.";

/// Gets the theme and works out its colors. `listed` tells whether it's from
/// Obsidian's list, which knows what the theme is made for.
pub async fn fetch(
    theme: &CommunityTheme,
    listed: bool,
    cx: &mut AsyncWindowContext,
) -> Result<ThemeFile, String> {
    let urls = stylesheet_urls(&theme.repo);
    let css = cx
        .update(|_, cx| run(cx, move |_| first_there(urls)))
        .map_err(|error| error.to_string())?
        .await?
        .ok_or(NO_THEME)?;
    let made_for = match listed {
        true => Sides {
            light: theme.light,
            dark: theme.dark,
        },
        false => sides(&css).ok_or(NO_THEME)?,
    };
    let answer = ask_page(PAGE, &question(&css), cx)
        .await
        .map_err(|error| format!("Its colors could not be read: {error}"))?;
    read_answer(&answer, made_for, &theme.repo, &theme.name, &theme.author)
}

fn first_there(urls: Vec<String>) -> Result<Option<String>, String> {
    for url in urls {
        if let Some(text) = block_on(themes::download(url))? {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

/// What to say after importing a theme that isn't to be seen yet, because it's
/// for light while it's dark, or the other way around.
pub fn unseen(theme: &ThemeFile, dark: bool) -> Option<String> {
    let (is, when) = match dark {
        true => ("light", "Light"),
        false => ("dark", "Dark"),
    };
    (!theme.has(dark)).then(|| {
        format!(
            "{} is only a {is} theme. Choose {when} above the themes to see it.",
            theme.name
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_engine::theme::bundled;

    #[test]
    fn says_when_a_theme_cannot_be_seen() {
        let mut theme = bundled().remove(1);
        assert_eq!(unseen(&theme, true), None);
        theme.light = None;
        assert_eq!(unseen(&theme, true), None);
        assert_eq!(
            unseen(&theme, false).as_deref(),
            Some("Catppuccin is only a dark theme. Choose Dark above the themes to see it.")
        );
    }
}
