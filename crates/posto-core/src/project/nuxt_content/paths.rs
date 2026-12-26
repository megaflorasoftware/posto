//! The paths that Nuxt Content gives pages, by its own `path-meta`, which are
//! also what `queryCollection('blog').path('/blog/first')` asks for.

use super::characters::CHARACTERS;
use super::NUXT_CONTENT;
use crate::paths::joined;
use crate::project::content_source::ContentSource;
use crate::project::entry_ids::{EntryFile, EntryIdSource};
use crate::project::routes::{split_path, FileRoute, SiteFiles};
use crate::schema::matching::match_entry;
use crate::types::{Collection, EntryType, PageFolder};
use regex::Regex;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// npm `slugify` with `lower`.
fn slug(text: &str) -> String {
    let allowed =
        |c: &char| c.is_ascii_alphanumeric() || c.is_whitespace() || "_$*+~.()'\"!-:@".contains(*c);
    let mut slug = String::new();
    for c in text.nfc() {
        let known = CHARACTERS.binary_search_by_key(&(c as u32), |(known, _)| *known);
        match known {
            Ok(at) if CHARACTERS[at].1 == "-" => slug.push(' '),
            Ok(at) => slug.extend(CHARACTERS[at].1.chars().filter(allowed)),
            Err(_) if c == '-' => slug.push(' '),
            Err(_) => slug.extend(Some(c).filter(allowed)),
        }
    }
    let words: Vec<_> = slug.split_whitespace().collect();
    words.join("-").to_lowercase()
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether a name is a version, whose numbers are all its own: `3.12.x`.
fn is_version(name: &str) -> bool {
    let numbers = name.strip_suffix(".x").unwrap_or(name);
    numbers.split('.').all(is_number)
}

/// The number that a file or folder is ordered by, with its dot: `1.` of
/// `1.intro`.
pub(super) fn order_of(name: &str) -> &str {
    match name.split_once('.') {
        Some((number, _)) if is_number(number) && !is_version(name) => &name[..=number.len()],
        _ => "",
    }
}

/// What a file or folder is in its page's path.
fn part(name: &str) -> String {
    if is_version(name) {
        return slug(name);
    }
    let name = &name[order_of(name).len()..];
    let name = name.strip_suffix(".draft").unwrap_or(name);
    if name == "index" {
        return String::new();
    }
    slug(name)
}

/// The path of the page that the file at `path` makes, both relative to the
/// site. `None` for a file that none of `pages` has.
fn page_path(pages: &[PageFolder], path: &str) -> Option<String> {
    let inside = pages
        .iter()
        .filter_map(|folder| Some((folder, path.strip_prefix(folder.path.as_str())?)));
    let (folder, inside) = inside.max_by_key(|(folder, _)| folder.path.len())?;
    let (folders, name, _) = split_path(inside);
    let whole = format!("{}/{folders}{name}", folder.url);
    let names = whole.split('/').filter(|name| !name.is_empty());
    // A colon is as good as a slash in its IDs.
    let names = names.flat_map(|name| name.split(':'));
    let parts: Vec<_> = names.map(part).collect();
    let path = parts.join("/");
    Some(format!("/{}", path.trim_matches('/')))
}

#[derive(Debug)]
pub(super) struct NuxtIds;

impl EntryIdSource for NuxtIds {
    /// A page's path, and of other entries what Nuxt Content calls the `stem`.
    fn derive(&self, entry: &EntryFile) -> String {
        let stem = || {
            let (folder, name, _) = split_path(entry.path);
            format!("{folder}{name}")
        };
        let pages = |(_, collection): (_, &Collection)| {
            let path = match collection.kind {
                EntryType::File => collection.path.clone(),
                EntryType::Collection => joined(&collection.path, entry.path),
            };
            page_path(&collection.pages, &path)
        };
        match entry.site.and_then(pages) {
            Some(path) => entry.field("path").map_or(path, str::to_string),
            None => stem(),
        }
    }

    fn calls(&self) -> &[Regex] {
        static CALLS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
            [
                r#"\bqueryCollection\(\s*(?:\w+\s*,\s*)?["'`](?P<collection>\w+)["'`]\s*\)\s*\.path\(\s*["'`](?P<id>[^"'`]+)["'`]"#,
                r#"\bqueryCollectionItemSurroundings\(\s*(?:\w+\s*,\s*)?["'`](?P<collection>\w+)["'`]\s*,\s*["'`](?P<id>[^"'`]+)["'`]"#,
            ]
            .map(|calls| Regex::new(calls).expect("entry calls"))
        });
        &*CALLS
    }
}

/// The addresses that pages have where the site shows them at their path, which
/// its own components decide.
pub(super) fn entry_routes(site: &SiteFiles) -> Vec<FileRoute> {
    let route = |(file, path): (&crate::types::FileEntry, &str)| {
        let collection = match_entry(site.config, site.root, &file.path)?;
        let origin = site.config.sources.get(&collection.name)?;
        if origin.source != NUXT_CONTENT.name() {
            return None;
        }
        let conventional = page_path(&collection.pages, path)?;
        let values = site.front_matter(path).unwrap_or_default();
        let own = values.get("path").and_then(|path| path.as_str());
        Some(FileRoute::new(
            file.key(),
            own.unwrap_or(&conventional),
            false,
        ))
    };
    site.entries().filter_map(route).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths that Nuxt Content 3.17 has for files of these names in
    /// `1.docs`, with the source `1.docs/**`.
    #[test]
    fn paths_are_those_of_nuxt_content() {
        let pages = [PageFolder {
            path: "content/1.docs/".into(),
            url: "/1.docs".into(),
        }];
        for (file, path) in [
            ("index.md", "/docs"),
            ("1.intro.md", "/docs/intro"),
            (
                "2.Getting Started/01.Install It.md",
                "/docs/getting-started/install-it",
            ),
            ("3.3.0.md", "/docs/3.3.0"),
            ("v1.2.md", "/docs/v1.2"),
            ("draft.draft.md", "/docs/draft"),
            ("index.draft.md", "/docs"),
            ("3.guide/index.md", "/docs/guide"),
            ("_under.md", "/docs/_under"),
            (".hidden.md", "/docs/.hidden"),
            ("Ünïcode & more.md", "/docs/unicode-and-more"),
            ("a_b.md", "/docs/a_b"),
            ("foo.bar.md", "/docs/foo.bar"),
            ("10-dash.md", "/docs/10-dash"),
            ("12.md", "/docs/12"),
            ("日本語.md", "/docs"),
            ("it's (a) \"test\"!.md", "/docs/it's-(a)-\"test\"!"),
            ("a@b+c.md", "/docs/a@b+c"),
            ("a:b.md", "/docs/a/b"),
            ("1.2.name.md", "/docs/2.name"),
            ("1..md", "/docs"),
            ("a~b.md", "/docs/a~b"),
            ("A--b.md", "/docs/a-b"),
            ("$5.md", "/docs/dollar5"),
        ] {
            let found = page_path(&pages, &format!("content/1.docs/{file}"));
            assert_eq!(found.as_deref(), Some(path), "{file}");
        }
        assert_eq!(page_path(&pages, "content/blog/a.md"), None);
    }

    #[test]
    fn a_prefix_takes_the_place_of_the_folders() {
        for (url, file, path) in [
            ("/news", "1.first.md", "/news/first"),
            ("/news", "index.md", "/news"),
            ("", "1.s/b.md", "/s/b"),
            ("", "index.md", "/"),
            ("fr2/", "a.md", "/fr2/a"),
        ] {
            let pages = [PageFolder {
                path: "content/x/".into(),
                url: url.into(),
            }];
            let found = page_path(&pages, &format!("content/x/{file}"));
            assert_eq!(found.as_deref(), Some(path));
        }
    }
}
