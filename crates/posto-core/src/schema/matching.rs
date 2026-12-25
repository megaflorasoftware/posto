//! Which collection a file or folder belongs to.

use super::frontmatter_fields;
use crate::types::{Collection, EntryType, SiteConfig};

fn with_slash(root: &str) -> String {
    if root.ends_with('/') {
        root.to_string()
    } else {
        format!("{root}/")
    }
}

/// Matches an absolute file path to a content entry. `file` entries match
/// exactly; `collection` entries match files under their folder (direct
/// children only when `subfolders: false`). First match wins. Entries with no
/// frontmatter fields never match — there is nothing to show in a form.
pub fn match_entry<'a>(
    config: &'a SiteConfig,
    root: &str,
    file_path: &str,
) -> Option<&'a Collection> {
    let rel = file_path.strip_prefix(&with_slash(root))?;
    for entry in &config.content {
        if frontmatter_fields(entry).is_empty() {
            continue;
        }
        if let Some(data_file) = &entry.data_file {
            if rel == data_file.path {
                return Some(entry);
            }
            continue;
        }
        match entry.kind {
            EntryType::File => {
                if rel == entry.path {
                    return Some(entry);
                }
            }
            EntryType::Collection => {
                let Some(remainder) = rel.strip_prefix(&format!("{}/", entry.path)) else {
                    continue;
                };
                if entry.subfolders == Some(false) && remainder.contains('/') {
                    continue;
                }
                return Some(entry);
            }
        }
    }
    None
}

/// Collection entry whose folder contains `dir_path` (an absolute directory),
/// honoring `subfolders: false`. Used by "new file" to pick the schema for a
/// sidebar directory. Unlike [`match_entry`], entries without frontmatter
/// fields still match — the filename pattern is useful regardless.
pub fn match_collection_for_dir<'a>(
    config: &'a SiteConfig,
    root: &str,
    dir_path: &str,
) -> Option<&'a Collection> {
    let rel = if dir_path == root {
        ""
    } else {
        dir_path.strip_prefix(&with_slash(root))?
    };
    config.content.iter().find(|entry| {
        entry.kind == EntryType::Collection
            && (rel == entry.path
                || (rel.starts_with(&format!("{}/", entry.path))
                    && entry.subfolders != Some(false)))
    })
}
