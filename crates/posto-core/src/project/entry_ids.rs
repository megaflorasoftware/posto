//! How a framework names entries, for reference pickers and image libraries.

use regex::Regex;
use std::sync::LazyLock;

pub trait EntryIdSource: Send + Sync + std::fmt::Debug {
    fn derive(&self, rel_path: &str, slug: Option<&str>) -> String;
    /// What only one entry of a collection can have. That's its ID, unless
    /// entries can share one, such as those that are one page in two languages.
    fn unique(&self, rel_path: &str, slug: Option<&str>) -> String {
        self.derive(rel_path, slug)
    }
    /// Finds the entries that a site's code asks for, by the groups
    /// `collection` and `id`.
    fn calls(&self) -> &[Regex] {
        &[]
    }
}

/// Path-based IDs used by Astro's default glob loader.
pub fn path_entry_id(rel_path: &str, slug: Option<&str>) -> String {
    if let Some(slug) = slug.filter(|slug| !slug.is_empty()) {
        return slug.to_string();
    }
    static EXTENSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.[^./]+$").unwrap());
    let without_extension = EXTENSION.replace(rel_path, "");
    let id = without_extension
        .split('/')
        .map(crate::js::github_slug)
        .collect::<Vec<_>>()
        .join("/");
    id.strip_suffix("/index").map_or(id.clone(), str::to_string)
}

#[derive(Debug)]
pub struct PathEntryIds;

impl EntryIdSource for PathEntryIds {
    fn derive(&self, rel_path: &str, slug: Option<&str>) -> String {
        path_entry_id(rel_path, slug)
    }

    fn calls(&self) -> &[Regex] {
        static CALLS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
            [
                r#"\bget(?:Data)?Entry(?:BySlug|ById)?\(\s*["'`](?P<collection>[^"'`]+)["'`]\s*,\s*["'`](?P<id>[^"'`]+)["'`]"#,
                r#"\{\s*collection\s*:\s*["'`](?P<collection>[^"'`]+)["'`]\s*,\s*id\s*:\s*["'`](?P<id>[^"'`]+)["'`]\s*,?\s*\}"#,
            ]
            .map(|calls| Regex::new(calls).expect("entry calls"))
        });
        &*CALLS
    }
}

pub static PATH_ENTRY_IDS: PathEntryIds = PathEntryIds;
