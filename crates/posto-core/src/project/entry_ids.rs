//! How a framework names entries, for reference pickers and image libraries.

use regex::Regex;
use std::sync::LazyLock;

pub trait EntryIdSource: Send + Sync + std::fmt::Debug {
    fn derive(&self, rel_path: &str, slug: Option<&str>) -> String;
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
}

pub static PATH_ENTRY_IDS: PathEntryIds = PathEntryIds;
