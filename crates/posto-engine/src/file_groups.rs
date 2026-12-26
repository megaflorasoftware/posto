//! The sidebar's file groups: folders from the backend, plus a group per
//! data-document collection whose entries are listed one by one.

use crate::data_entries::{document_format, entry_title};
use posto_core::js::scalar_string;
use posto_core::project::data_document::{
    collection_entries, data_entry_values, is_positional, parse_data_document,
};
use posto_core::project::entry_identity::identify;
use posto_core::schema::matching::{has_other_types, match_entry};
use posto_core::schema::names::texts_by_name;
use posto_core::{Collection, DataEntryRef, FileEntry, FileGroup, SiteConfig};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The backend's folder listing for `root`, with the files that the site's
/// collections have. Blocks.
pub fn load_physical_groups(root: &str, config: &SiteConfig) -> Result<Vec<FileGroup>, String> {
    let has_others = has_other_types(config);
    let is_entry = |path: &str| {
        let entry = has_others
            .then(|| match_entry(config, root, path))
            .flatten();
        // The entries of a data file, or the one that it is, have a group.
        entry.is_some_and(|entry| entry.data_file.is_none())
    };
    posto_backend::fs::list_entry_files(root.to_string(), &is_entry)
}

/// One group per data-document collection, each entry a sidebar file.
/// Blocks. Missing or unreadable documents are left out, never hiding the
/// folders.
pub fn load_data_groups(root: &str, config: Option<&SiteConfig>) -> Vec<FileGroup> {
    config
        .into_iter()
        .flat_map(|config| config.content.iter())
        .filter_map(|collection| {
            let data_file = collection.data_file.as_ref()?;
            let path = format!("{root}/{}", data_file.path);
            let source = posto_backend::fs::read_text_file(path).ok()?;
            data_group(root, collection, &source)
        })
        .collect()
}

/// The values that labels and sorting can name, as text.
pub(crate) fn named_scalars(values: &Map<String, Value>) -> BTreeMap<String, String> {
    let text = |_: &[&str], value: &Value| {
        let scalar = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_));
        scalar.then(|| scalar_string(value))
    };
    texts_by_name(values, &text).into_iter().collect()
}

/// A data collection's group from its document's text; `None` when the
/// collection has no data file or the document doesn't parse.
pub fn data_group(root: &str, collection: &Collection, source: &str) -> Option<FileGroup> {
    let data_file = collection.data_file.as_ref()?;
    let path = format!("{root}/{}", data_file.path);
    let parsed = parse_data_document(source, document_format(data_file.format));
    if parsed.error.is_some() {
        return None;
    }
    let entries = collection_entries(collection, &parsed);
    let identities = identify(&parsed, &entries, is_positional(collection));
    let files = entries
        .into_iter()
        .zip(identities)
        .filter_map(|(locator, identity)| {
            let values = data_entry_values(&parsed, &locator)?;
            let frontmatter = named_scalars(&values);
            let title = entry_title(&values, is_positional(collection));
            let title = title.map_or_else(|| locator.id.clone(), str::to_string);
            let entry = DataEntryRef {
                collection: collection.name.clone(),
                id: locator.id,
                path: locator.path,
                format: data_file.format,
                identity,
            };
            Some(FileEntry {
                name: entry.id.clone(),
                path: path.clone(),
                key: Some(entry.key(&path)),
                title: Some(title),
                frontmatter: Some(frontmatter),
                data_entry: Some(entry),
                folder: None,
            })
        })
        .collect();
    Some(FileGroup {
        label: collection
            .label
            .clone()
            .unwrap_or_else(|| collection.name.clone()),
        path,
        kind: Some("data".to_string()),
        files,
        data_collection: Some(collection.name.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn authors() -> Collection {
        serde_json::from_value(json!({
            "name": "authors", "type": "collection", "path": "data",
            "dataFile": {"format": "json", "path": "data/authors.json"}, "fields": []
        }))
        .expect("collection")
    }

    #[test]
    fn lists_each_data_entry() {
        let source = r#"[{"id": "ada", "name": "Ada", "age": 36, "tags": ["x"]}, {"id": "bob"}]"#;
        let group = data_group("/site", &authors(), source).expect("group");
        assert_eq!(group.label, "authors");
        assert_eq!(group.kind.as_deref(), Some("data"));
        let ada = &group.files[0];
        assert_eq!(
            ada.key.as_deref(),
            Some("/site/data/authors.json#authors:0")
        );
        assert_eq!(ada.title.as_deref(), Some("Ada"));
        assert_eq!(
            ada.frontmatter
                .as_ref()
                .and_then(|f| f.get("age"))
                .map(String::as_str),
            Some("36")
        );
        assert_eq!(ada.frontmatter.as_ref().and_then(|f| f.get("tags")), None);
        assert_eq!(group.files[1].title.as_deref(), Some("bob"));
        assert_eq!(data_group("/site", &authors(), "[ broken"), None);
    }
}
