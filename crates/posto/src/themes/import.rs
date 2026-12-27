//! Turns an Obsidian theme on GitHub into one of Posto's.

use super::packed::unpack;
use posto_backend::{block_on, themes};
use posto_engine::theme::community::{license_urls, manifest_url, stylesheet_urls, CommunityTheme};
use posto_engine::theme::reader::{read_theme, sides, Sides};
use posto_engine::theme::ThemeFile;

const NO_THEME: &str = "There's no Obsidian theme in this repository.";

/// Gets the theme and works out what it looks like, and the fonts that come with
/// it. `listed` tells whether it's from Obsidian's list, which knows what the theme
/// is made for. This blocks.
pub fn fetch(theme: &CommunityTheme, listed: bool) -> Result<(ThemeFile, Vec<Vec<u8>>), String> {
    // Without it another version might be taken, so it has to be known.
    let manifest = match manifest_url(&theme.repo) {
        Some(url) => block_on(themes::download(url))?,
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
    let mut read = read_theme(&css, made_for, &theme.repo, &theme.name, &theme.author);
    if !read.has_any() {
        return Err("Its stylesheet can't be read.".to_string());
    }
    let fonts = unpack(&css, &mut read);
    // It's asked for again when someone wants to see it.
    read.license = fetch_license(&theme.repo).ok();
    Ok((read, fonts))
}

/// Gets the license in a repository, or nothing if there is none for sure. This
/// blocks.
pub fn fetch_license(repo: &str) -> Result<String, String> {
    for url in license_urls(repo) {
        if let Some(text) = block_on(themes::download_page(url))? {
            return Ok(text.trim().to_string());
        }
    }
    Ok(String::new())
}

fn first_there(urls: Vec<String>) -> Result<Option<String>, String> {
    for url in urls {
        if let Some(text) = block_on(themes::download(url))? {
            return Ok(Some(text));
        }
    }
    Ok(None)
}
