//! How a framework names entries, for reference pickers and image libraries.

use crate::project::routes::split_path;
use crate::schema::matching::path_in_collection;
use crate::types::{Collection, SiteConfig};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// An entry's file, as far as its ID can depend on it.
#[derive(Clone, Copy, Default)]
pub struct EntryFile<'a> {
    /// Relative to its collection's folder.
    pub path: &'a str,
    /// The scalar values in its frontmatter, as text.
    pub fields: Option<&'a BTreeMap<String, String>>,
    /// The site's config and the entry's collection, unless only its path is
    /// known.
    pub site: Option<(&'a SiteConfig, &'a Collection)>,
}

impl<'a> EntryFile<'a> {
    pub fn at(path: &'a str) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    pub fn field(&self, name: &str) -> Option<&'a str> {
        let value = self.fields?.get(name)?;
        (!value.is_empty()).then_some(value)
    }
}

pub trait EntryIdSource: Send + Sync + std::fmt::Debug {
    fn derive(&self, entry: &EntryFile) -> String;
    /// What only one entry of a collection can have. That's its ID, unless
    /// entries can share one, such as those that are one page in two languages.
    fn unique(&self, entry: &EntryFile) -> String {
        self.derive(entry)
    }
    /// Finds the entries that a site's code asks for, by the groups
    /// `collection` and `id`.
    fn calls(&self) -> &[Regex] {
        &[]
    }
}

/// The IDs of one collection's entries.
#[derive(Clone, Copy)]
pub struct EntryIds<'a> {
    pub(super) source: &'static dyn EntryIdSource,
    pub(super) root: &'a str,
    pub(super) config: &'a SiteConfig,
    pub(super) collection: &'a Collection,
}

impl EntryIds<'_> {
    fn entry<'f>(
        &'f self,
        path: &'f str,
        fields: Option<&'f BTreeMap<String, String>>,
    ) -> EntryFile<'f> {
        let inside = path_in_collection(self.collection, self.root, path);
        EntryFile {
            path: inside.unwrap_or(path),
            fields,
            site: Some((self.config, self.collection)),
        }
    }

    /// The ID of the entry in the file at `path`, whose frontmatter has these
    /// values.
    pub fn of(&self, path: &str, fields: Option<&BTreeMap<String, String>>) -> String {
        self.source.derive(&self.entry(path, fields))
    }

    /// What no other entry of the collection can have.
    pub fn unique(&self, path: &str, fields: Option<&BTreeMap<String, String>>) -> String {
        self.source.unique(&self.entry(path, fields))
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

/// The same, in a collection that can have IDs of the kind before those.
pub fn collection_entry_id(collection: &Collection, rel_path: &str, slug: Option<&str>) -> String {
    match collection.plain_entry_ids {
        Some(true) => {
            let end = rel_path.rfind('.').unwrap_or(rel_path.len());
            rel_path[..end].to_string()
        }
        _ => path_entry_id(rel_path, slug),
    }
}

#[derive(Debug)]
pub struct PathEntryIds;

impl EntryIdSource for PathEntryIds {
    fn derive(&self, entry: &EntryFile) -> String {
        match entry.site {
            Some((_, collection)) => {
                collection_entry_id(collection, entry.path, entry.field("slug"))
            }
            None => path_entry_id(entry.path, entry.field("slug")),
        }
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

/// An entry's path as it is, without its extension, and without the `index` of a
/// folder: what content libraries call it, for want of an ID.
#[derive(Debug)]
pub struct StemEntryIds;

impl EntryIdSource for StemEntryIds {
    fn derive(&self, entry: &EntryFile) -> String {
        let (folder, name, _) = split_path(entry.path);
        match (folder.strip_suffix('/'), name) {
            (Some(folder), "index") => folder.to_string(),
            _ => format!("{folder}{name}"),
        }
    }
}

pub static STEM_ENTRY_IDS: StemEntryIds = StemEntryIds;
