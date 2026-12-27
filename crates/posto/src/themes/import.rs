//! Turns an Obsidian theme on GitHub into one of Posto's.

use posto_backend::{block_on, themes};
use posto_engine::theme::community::{manifest_url, stylesheet_urls, CommunityTheme};
use posto_engine::theme::reader::{read_theme, sides, Sides};
use posto_engine::theme::ThemeFile;

const NO_THEME: &str = "There's no Obsidian theme in this repository.";

/// Gets the theme and works out its colors. `listed` tells whether it's from
/// Obsidian's list, which knows what the theme is made for. This blocks.
pub fn fetch(theme: &CommunityTheme, listed: bool) -> Result<ThemeFile, String> {
    let manifest = match manifest_url(&theme.repo) {
        // The stylesheet is what matters, and it may be there all the same.
        Some(url) => block_on(themes::download(url)).ok().flatten(),
        None => None,
    };
    let urls = stylesheet_urls(&theme.repo, manifest.as_deref());
    let css = first_there(urls)?.ok_or(NO_THEME)?;
    let made_for = match listed {
        true => Sides {
            light: theme.light,
            dark: theme.dark,
        },
        false => sides(&css).ok_or(NO_THEME)?,
    };
    Ok(read_theme(
        &css,
        made_for,
        &theme.repo,
        &theme.name,
        &theme.author,
    ))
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
