//! Which files a collection has whose place a config declares, and how they're
//! listed.

use crate::paths::capitalized;
use crate::project::schemas::content_config::{CollectionSource, Location};
use crate::schema::matching::{glob_types, is_binary};
use crate::types::{Collection, DataFile, DataFormat, EntryType, Field};
use regex::Regex;
use std::sync::LazyLock;

/// Every extension the entries of a folder may have, in the order its globs
/// name them. `None` when any file will do.
pub(crate) fn entry_extensions(include: &[String]) -> Option<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    for pattern in include {
        let extensions = glob_types(pattern);
        if extensions.is_empty() {
            return None;
        }
        for extension in extensions {
            if !found.contains(&extension) {
                found.push(extension);
            }
        }
    }
    (!found.is_empty()).then_some(found)
}

pub(crate) fn is_markdown(extension: &str) -> bool {
    ["md", "mdx", "markdown"].contains(&extension)
}

/// A collection's entry in the config. `None` when its files hold neither text
/// nor data.
pub(crate) fn collection_entry(
    name: &str,
    source: &CollectionSource,
    fields: Vec<Field>,
) -> Option<Collection> {
    static DATA_FORMAT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(json|ya?ml|toml)$").unwrap());
    let entry = Collection {
        name: name.to_string(),
        label: Some(capitalized(name)),
        kind: EntryType::Collection,
        fields,
        opaque_entry_ids: source.custom_ids.then_some(true),
        plain_entry_ids: source.plain_ids.then_some(true),
        ..Collection::default()
    };
    let (base, include, exclude) = match &source.location {
        Location::Unresolved { .. } | Location::Parsed { .. } => {
            return Some(Collection {
                unresolved: Some(true),
                ..entry
            })
        }
        Location::File { path } => {
            let format = DATA_FORMAT.captures(path)?[1].to_lowercase();
            let format = match format.as_str() {
                "json" => DataFormat::Json,
                "toml" => DataFormat::Toml,
                _ => DataFormat::Yaml,
            };
            return Some(Collection {
                path: path.clone(),
                data_file: Some(DataFile {
                    format,
                    path: path.clone(),
                    positional: None,
                }),
                ..entry
            });
        }
        Location::Folder {
            base,
            include,
            exclude,
        } => (base, include, exclude),
    };
    // One extension is the collection's. A mix (md and mdx) leaves it open.
    let extensions = entry_extensions(include).unwrap_or_default();
    let extension = match extensions.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    if !extensions.is_empty() && extensions.iter().all(|extension| is_binary(extension)) {
        return None;
    }
    // One beside Markdown is the exception.
    let markdown = extensions.is_empty() || extensions.iter().any(|name| is_markdown(name));
    let usual = extension.as_deref().filter(|_| !markdown);
    let usual = usual.or(extensions.first().map(String::as_str).filter(|_| !markdown));
    let patterns = |patterns: &[String]| (!patterns.is_empty()).then(|| patterns.to_vec());
    Some(Collection {
        path: base.clone(),
        include: patterns(include),
        exclude: patterns(exclude),
        subfolders: (!include.is_empty() && include.iter().all(|pattern| !pattern.contains('/')))
            .then_some(false),
        filename_fallback: Some(format!(
            "{{primary}}.{}",
            usual.or(extension.as_deref()).unwrap_or("md")
        )),
        extension,
        ..entry
    })
}
