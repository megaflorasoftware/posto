//! The sidebar's file groups: folders from the backend, plus a group per
//! data-document collection whose entries are listed one by one. Ported
//! from `useFileGroups.ts`.
//!
//! ```ignore
//! let mut groups = FileGroups::default();
//! // On a background thread:
//! let physical = load_physical_groups(root);
//! let data = load_data_groups(root, Some(&config));
//! // Back on the UI thread:
//! if let Err(error) = groups.set_physical(physical) { notify_error(error) }
//! groups.set_data(data);
//! // After FileEvent::Saved:
//! groups.update_sidebar_title(&path, &content);
//! ```

use crate::data_entries::document_format;
use posto_core::frontmatter::{can_have_frontmatter, scalar_frontmatter};
use posto_core::js::scalar_string;
use posto_core::project::data_document::{
    collection_entries, data_entry_values, is_positional, parse_data_document,
};
use posto_core::{Collection, DataEntryRef, FileEntry, FileGroup, PathSegment, SiteConfig};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileGroups {
    physical: Vec<FileGroup>,
    data: Vec<FileGroup>,
}

impl FileGroups {
    /// Folders, then data collections.
    pub fn groups(&self) -> Vec<FileGroup> {
        self.physical.iter().chain(&self.data).cloned().collect()
    }

    /// Takes a fresh folder listing. A failed listing empties the folders;
    /// the error is for the user.
    pub fn set_physical(&mut self, listed: Result<Vec<FileGroup>, String>) -> Result<(), String> {
        match listed {
            Ok(groups) => {
                self.physical = groups;
                Ok(())
            }
            Err(error) => {
                self.physical.clear();
                Err(error)
            }
        }
    }

    pub fn set_data(&mut self, groups: Vec<FileGroup>) {
        self.data = groups;
    }

    /// After a save, the file's title and frontmatter as the sidebar shows
    /// them, without listing the folder again.
    pub fn update_sidebar_title(&mut self, path: &str, content: &str) {
        let frontmatter: Option<BTreeMap<String, String>> = can_have_frontmatter(path)
            .then(|| scalar_frontmatter(content))
            .flatten()
            .map(|pairs| pairs.into_iter().collect());
        let title = frontmatter
            .as_ref()
            .and_then(|frontmatter| frontmatter.get("title").or_else(|| frontmatter.get("name")))
            .cloned();
        for file in self
            .physical
            .iter_mut()
            .flat_map(|group| group.files.iter_mut())
        {
            if file.path == path {
                file.title.clone_from(&title);
                file.frontmatter.clone_from(&frontmatter);
            }
        }
    }
}

/// The backend's folder listing for `root`. Blocks.
pub fn load_physical_groups(root: &str) -> Result<Vec<FileGroup>, String> {
    posto_backend::fs::list_files(root.to_string())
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

fn path_key(path: &[PathSegment]) -> String {
    path.iter()
        .map(|segment| match segment {
            PathSegment::Key(key) => key.clone(),
            PathSegment::Index(index) => index.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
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
    let files = collection_entries(collection, &parsed)
        .into_iter()
        .filter_map(|locator| {
            let values = data_entry_values(&parsed, &locator)?;
            let frontmatter: BTreeMap<String, String> = values
                .iter()
                .filter(|(_, value)| {
                    matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
                })
                .map(|(key, value)| (key.clone(), scalar_string(value)))
                .collect();
            let text = |key: &&str| values.get(*key).and_then(Value::as_str);
            let title = ["title", "name"].iter().find_map(text);
            // Its place in the list says nothing about it.
            let title = title.or_else(|| {
                let first = || values.values().find_map(Value::as_str);
                is_positional(collection)
                    .then(|| text(&"label").or_else(first))
                    .flatten()
            });
            let title = title.map_or_else(|| locator.id.clone(), str::to_string);
            Some(FileEntry {
                name: locator.id.clone(),
                path: path.clone(),
                key: Some(format!(
                    "{path}#{}:{}",
                    collection.name,
                    path_key(&locator.path)
                )),
                title: Some(title),
                frontmatter: Some(frontmatter),
                data_entry: Some(DataEntryRef {
                    collection: collection.name.clone(),
                    id: locator.id,
                    path: locator.path,
                    format: data_file.format,
                }),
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

    #[test]
    fn updates_titles_after_a_save() {
        let mut groups = FileGroups::default();
        let file = FileEntry {
            name: "a.md".into(),
            path: "/site/a.md".into(),
            title: Some("Old".into()),
            ..FileEntry::default()
        };
        groups
            .set_physical(Ok(vec![FileGroup {
                files: vec![file],
                ..FileGroup::default()
            }]))
            .expect("listed");
        groups.set_data(vec![data_group("/site", &authors(), "[]").expect("group")]);
        groups.update_sidebar_title("/site/a.md", "---\nname: Named\n---\n");
        let all = groups.groups();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].files[0].title.as_deref(), Some("Named"));
        assert!(groups.set_physical(Err("gone".into())).is_err());
        assert_eq!(groups.groups().len(), 1);
    }
}
