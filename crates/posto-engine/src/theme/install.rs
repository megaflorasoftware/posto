//! Turns an Obsidian theme on GitHub into one of Posto's.

use super::community::{
    license_urls, manifest_url, read_list, stylesheet_urls, CommunityTheme, DOWNLOADS_URL, LIST_URL,
};
use super::packed::unpack;
use crate::theme::reader::{read_theme, sides, Sides};
use crate::theme::ThemeFile;
use posto_backend::{block_on, themes};
use std::time::Duration;

/// How long the list waits for how often each was downloaded.
const COUNTS_TIME: Duration = Duration::from_secs(3);
const NO_THEME: &str = "There's no Obsidian theme in this repository.";

/// Gets the list of themes there are. This blocks.
pub fn fetch_list() -> Result<Vec<CommunityTheme>, String> {
    let downloads = std::thread::spawn(|| {
        block_on(themes::download_within(
            DOWNLOADS_URL.to_string(),
            COUNTS_TIME,
        ))
    });
    // Without a list there's no need to wait for them.
    let list = block_on(themes::download(LIST_URL.to_string()))?;
    let list = list.ok_or("Obsidian's list of themes is gone")?;
    let downloads = downloads.join();
    // Only what order they are in depends on these.
    let downloads = downloads.ok().and_then(Result::ok).flatten();
    read_list(&list, downloads.as_deref())
}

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
