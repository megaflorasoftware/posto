//! Every file of a site, and those whose text can refer to its media.

use super::image_library_references::group_paths;
use crate::redirects::HostFile;
use posto_core::FileGroup;
use std::collections::HashSet;

/// What pages are made of and with, besides scripts and stylesheets.
const TEXT_EXTENSIONS: [&str; 62] = [
    "adoc",
    "astro",
    "cjs",
    "csv",
    "cts",
    "css",
    "ejs",
    "erb",
    "gohtml",
    "haml",
    "handlebars",
    "hbs",
    "htm",
    "html",
    "js",
    "json",
    "json5",
    "jsonc",
    "jsx",
    "less",
    "liquid",
    "markdoc",
    "markdown",
    "md",
    "mdoc",
    "mdx",
    "mjs",
    "mts",
    "mustache",
    "njk",
    "org",
    "pcss",
    "php",
    "postcss",
    "pug",
    "qmd",
    "rb",
    "rss",
    "rst",
    "sass",
    "scss",
    "shtml",
    "slim",
    "styl",
    "svelte",
    "svx",
    "tmpl",
    "toml",
    "ts",
    "tsv",
    "tsx",
    "twig",
    "txt",
    "vto",
    "vue",
    "webc",
    "webmanifest",
    "xhtml",
    "xml",
    "xsl",
    "yaml",
    "yml",
];

/// Sites have generated data that is larger, but nobody writes that.
const LARGEST: u64 = 8 * 1024 * 1024;

pub struct SiteText {
    pub path: String,
    /// In a repository of its own inside of the site's, such as a theme, where
    /// a change wouldn't be published.
    pub separate: bool,
}

#[derive(Default)]
pub struct SiteList {
    pub files: Vec<String>,
    pub text: Vec<SiteText>,
}

pub fn is_site_text(path: &str) -> bool {
    let has_type = path.rsplit_once('.').is_some_and(|(_, extension)| {
        TEXT_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    });
    has_type || HostFile::of(path).is_some()
}

/// Reads the site's folders, but for what its tools install and build. The
/// content in `groups` comes first. Blocks.
pub fn list_site(root: &str, groups: &[FileGroup]) -> SiteList {
    let mut list = SiteList::default();
    let content = group_paths(groups);
    let known: HashSet<&str> = content.iter().map(String::as_str).collect();
    let mut others = Vec::new();
    let mut separate = HashSet::new();
    for file in posto_backend::fs::site_files(root) {
        if file.separate {
            separate.insert(file.path.clone());
        }
        if !known.contains(file.path.as_str()) && is_site_text(&file.path) && file.size <= LARGEST {
            others.push(file.path.clone());
        }
        list.files.push(file.path);
    }
    list.text = content
        .into_iter()
        .chain(others)
        .map(|path| SiteText {
            separate: separate.contains(&path),
            path,
        })
        .collect();
    list
}
