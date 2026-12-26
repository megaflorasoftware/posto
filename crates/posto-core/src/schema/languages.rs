//! Which language a file is in, by its name or its folder, and what's left of
//! its path without that.

use crate::paths::{below, folder_of, joined, name_of};
use crate::types::{Collection, Language, SiteConfig};

/// `first`, `.fr` and `.md` of `first.fr.md`, where French is one of the
/// site's languages. The one that needs no name has none.
pub fn name_parts<'a>(name: &'a str, languages: &[Language]) -> (&'a str, &'a str, &'a str) {
    let (stem, extension) = match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    let language = stem.rfind('.').filter(|dot| {
        let code = &stem[dot + 1..];
        let mut languages = languages.iter();
        *dot > 0 && languages.any(|language| language.code.eq_ignore_ascii_case(code))
    });
    let (stem, language) = stem.split_at(language.unwrap_or(stem.len()));
    (stem, language, extension)
}

/// What's below the innermost folder of a language that has `path`, and that
/// language.
fn in_folder<'a, 'p>(path: &'p str, languages: &'a [Language]) -> Option<(&'a Language, &'p str)> {
    let found = languages.iter().filter_map(|language| {
        let folder = language.folder.as_deref()?;
        Some((language, below(folder, path)?))
    });
    found.min_by_key(|(_, inner)| inner.len())
}

/// The language of the file at `path`, relative to the site, if that says any.
pub(crate) fn language_of<'a>(path: &str, languages: &'a [Language]) -> Option<&'a Language> {
    let (_, code, _) = name_parts(name_of(path), languages);
    let mut named = languages.iter();
    let named = code
        .strip_prefix('.')
        .and_then(|code| named.find(|known| known.code.eq_ignore_ascii_case(code)));
    named.or_else(|| Some(in_folder(path, languages)?.0))
}

/// An entry's path in its collection, for the file at `path`, relative to the
/// site: without its extension, its language and what index files are called.
pub(crate) fn path_of_entry(config: &SiteConfig, collection: &Collection, path: &str) -> String {
    let name = name_of(path);
    let inside = below(&collection.path, path).unwrap_or(name);
    // One collection can have the folders of several languages in it.
    let inside = match in_folder(path, &config.languages) {
        Some((_, inner)) if inner.len() < inside.len() => inner,
        _ => inside,
    };
    let folder = folder_of(inside);
    if collection.is_index(name) || config.layout.is_section_page(name) {
        return folder.to_string();
    }
    let (stem, _, _) = name_parts(name, &config.languages);
    joined(folder, stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::layout::SiteLayout;
    use serde_json::json;

    #[test]
    fn a_path_says_the_language_and_the_rest() {
        let languages = json!([
            { "code": "en" }, { "code": "fr", "folder": "content/fr" }, { "code": "pt-BR" }
        ]);
        let config = SiteConfig {
            languages: serde_json::from_value(languages).unwrap(),
            layout: SiteLayout {
                section_pages: true,
                ..SiteLayout::default()
            },
            ..SiteConfig::default()
        };
        let at = |path: &str, index: Option<&str>| Collection {
            path: path.into(),
            index_name: index.map(str::to_string),
            ..Collection::default()
        };
        let posts = at("content/posts", None);
        let all = at("content", None);
        let pages = at("src/routes/blog", Some("+page"));
        for (collection, path, language, rest) in [
            (&posts, "content/posts/a.md", None, "a"),
            (
                &posts,
                "content/posts/2024/a.pt-br.md",
                Some("pt-BR"),
                "2024/a",
            ),
            (&posts, "content/posts/a/index.md", None, "a"),
            (&posts, "content/posts/a/index.en.md", Some("en"), "a"),
            (&posts, "content/posts/index.md", None, ""),
            (&posts, "content/posts/a/_index.md", None, "a"),
            (&posts, "content/posts/node.js.md", None, "node.js"),
            (&all, "content/fr/posts/a.md", Some("fr"), "posts/a"),
            (&all, "content/posts/a.md", None, "posts/a"),
            (
                &at("content/fr/posts", None),
                "content/fr/posts/a.md",
                Some("fr"),
                "a",
            ),
            (&pages, "src/routes/blog/a/+page.md", None, "a"),
            (&pages, "src/routes/blog/a/index.md", None, "a/index"),
            (
                &at("content/about.md", None),
                "content/about.md",
                None,
                "about",
            ),
        ] {
            let found = language_of(path, &config.languages).map(|known| known.code.as_str());
            assert_eq!(found, language, "{path}");
            assert_eq!(path_of_entry(&config, collection, path), rest, "{path}");
        }
    }
}
