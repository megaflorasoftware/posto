//! The collection settings and collection order dialogs: what they read
//! from `.posto` and what they write back. Ported from
//! `CollectionSettingsDialog.tsx` and `CollectionOrderDialog.tsx`. Both keep
//! keys they don't own, so hand-added settings survive a save.
//!
//! ```ignore
//! let mut settings = CollectionSettings::load(root, &collection.name); // blocks
//! settings.display_name = "Writing".into();
//! settings.save(root, &collection.name)?; // blocks; then reload the schemas
//!
//! let mut order = CollectionOrder::load(root, &collections_in_display_order); // blocks
//! order.move_item(2, -1);
//! order.save(root)?; // blocks
//! ```

use crate::date_values::js_trim;
use crate::field_templates::collection_settings_path;
use crate::form_model::SelectValue;
use posto_core::posto::config::{
    parse_posto_collection, update_posto_collection_source, update_posto_index_source,
    PostoCollectionSettings, LABEL_SORT, POSTO_INDEX_PATH,
};
use posto_core::{CollectionSort, ContentEntry, FileEntry, Label, SortDirection};

/// The select works with whole sort tokens: `fields.<name>` for a field
/// (hand-written bare names get the prefix) or the entry label.
fn sort_token(token: &str) -> String {
    if token == LABEL_SORT || token.starts_with("fields.") {
        token.to_string()
    } else {
        format!("fields.{token}")
    }
}

/// The settings dialog's state.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionSettings {
    /// The file's text as read, so keys the dialog doesn't own survive.
    source: Option<String>,
    pub display_name: String,
    pub entry_name: String,
    pub sort_by: Option<String>,
    pub sort_direction: SortDirection,
    pub pinned: Vec<String>,
}

impl CollectionSettings {
    /// Reads the collection's settings file. Blocks. A missing or
    /// unreadable file starts from defaults.
    pub fn load(root: &str, collection: &str) -> Self {
        let source =
            posto_backend::fs::read_text_file(collection_settings_path(root, collection)).ok();
        Self::from_source(source)
    }

    pub fn from_source(source: Option<String>) -> Self {
        let settings = source.as_deref().and_then(parse_posto_collection);
        let settings = settings.as_ref();
        Self {
            display_name: settings
                .and_then(|s| s.display_name.clone())
                .unwrap_or_default(),
            entry_name: settings
                .and_then(|s| s.entry_name.clone())
                .unwrap_or_default(),
            sort_by: settings
                .and_then(|s| s.sort.as_ref())
                .map(|sort| sort_token(&sort.by)),
            sort_direction: settings
                .and_then(|s| s.sort.as_ref())
                .map_or(SortDirection::Desc, |sort| sort.direction),
            pinned: settings.and_then(|s| s.pinned.clone()).unwrap_or_default(),
            source,
        }
    }

    /// The dialog title.
    pub fn title(collection: &ContentEntry) -> String {
        format!(
            "{} settings",
            collection.label.as_deref().unwrap_or(&collection.name)
        )
    }

    /// What entries can sort by: their label, or any field that isn't an
    /// object or a list.
    pub fn sort_fields(collection: &ContentEntry) -> Vec<SelectValue> {
        let mut fields = vec![SelectValue {
            value: LABEL_SORT.to_string(),
            label: "Entry label".to_string(),
        }];
        fields.extend(
            collection
                .fields
                .iter()
                .filter(|field| field.kind != "object" && !field.is_list())
                .map(|field| SelectValue {
                    value: format!("fields.{}", field.name),
                    label: match &field.label {
                        Some(Label::Text(label)) => label.clone(),
                        _ => field.name.clone(),
                    },
                }),
        );
        fields
    }

    /// Suggestions for pinning: the collection's file names.
    pub fn pin_suggestions(files: &[FileEntry]) -> Vec<String> {
        files.iter().map(|file| file.name.clone()).collect()
    }

    /// The settings a save writes. Cleared fields fall back to the derived
    /// config.
    pub fn settings(&self) -> PostoCollectionSettings {
        let trimmed = |value: &str| {
            let value = js_trim(value);
            (!value.is_empty()).then(|| value.to_string())
        };
        PostoCollectionSettings {
            display_name: trimmed(&self.display_name),
            entry_name: trimmed(&self.entry_name),
            sort: self.sort_by.as_ref().map(|by| CollectionSort {
                by: by.clone(),
                direction: self.sort_direction,
            }),
            pinned: (!self.pinned.is_empty()).then(|| self.pinned.clone()),
            ..PostoCollectionSettings::default()
        }
    }

    /// The file's new text.
    pub fn content(&self) -> String {
        update_posto_collection_source(self.source.as_deref(), &self.settings())
    }

    /// Writes the settings file. Blocks.
    pub fn save(&self, root: &str, collection: &str) -> Result<(), String> {
        posto_backend::fs::write_text_file(
            collection_settings_path(root, collection),
            self.content(),
        )
    }
}

/// The collection order dialog's state.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionOrder {
    /// The file's text as read, so other settings survive.
    source: Option<String>,
    /// Collection names, starting in display order, so saving without
    /// changes pins the order the user already sees.
    pub order: Vec<String>,
    labels: Vec<(String, String)>,
}

impl CollectionOrder {
    /// Reads `.posto/index.json`. Blocks. `collections` are in display
    /// order.
    pub fn load(root: &str, collections: &[ContentEntry]) -> Self {
        let source = posto_backend::fs::read_text_file(format!("{root}/{POSTO_INDEX_PATH}")).ok();
        Self::from_source(source, collections)
    }

    pub fn from_source(source: Option<String>, collections: &[ContentEntry]) -> Self {
        Self {
            source,
            order: collections.iter().map(|entry| entry.name.clone()).collect(),
            labels: collections
                .iter()
                .map(|entry| {
                    (
                        entry.name.clone(),
                        entry.label.clone().unwrap_or_else(|| entry.name.clone()),
                    )
                })
                .collect(),
        }
    }

    /// A collection's label in the list.
    pub fn label<'a>(&'a self, name: &'a str) -> &'a str {
        self.labels
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map_or(name, |(_, label)| label.as_str())
    }

    /// Moves the collection at `index` up (-1) or down (1); nothing at the
    /// ends.
    pub fn move_item(&mut self, index: usize, delta: isize) {
        let Some(target) = index.checked_add_signed(delta) else {
            return;
        };
        if index < self.order.len() && target < self.order.len() {
            self.order.swap(index, target);
        }
    }

    pub fn content(&self) -> String {
        update_posto_index_source(self.source.as_deref(), &self.order)
    }

    /// Writes `.posto/index.json`. Blocks.
    pub fn save(&self, root: &str) -> Result<(), String> {
        posto_backend::fs::write_text_file(format!("{root}/{POSTO_INDEX_PATH}"), self.content())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn collection() -> ContentEntry {
        serde_json::from_value(json!({
            "name": "posts", "label": "Posts", "type": "collection", "path": "posts",
            "fields": [
                {"name": "title", "label": "Title", "type": "string"},
                {"name": "date", "type": "date"},
                {"name": "tags", "type": "string", "list": true},
                {"name": "seo", "type": "object", "fields": []}
            ]
        }))
        .expect("collection")
    }

    #[test]
    fn reads_settings_and_normalizes_sort_tokens() {
        let source = r#"{"displayName":"Writing","sort":{"by":"date","direction":"asc"},"pinned":["a.md"],"custom":1}"#;
        let settings = CollectionSettings::from_source(Some(source.into()));
        assert_eq!(settings.display_name, "Writing");
        assert_eq!(settings.sort_by.as_deref(), Some("fields.date"));
        assert_eq!(settings.sort_direction, SortDirection::Asc);
        assert_eq!(settings.pinned, ["a.md"]);
        let empty = CollectionSettings::from_source(None);
        assert_eq!(empty.sort_direction, SortDirection::Desc);
        assert_eq!(empty.sort_by, None);
    }

    #[test]
    fn saving_keeps_keys_the_dialog_does_not_own() {
        let source = r#"{"displayName":"Writing","custom":1}"#;
        let mut settings = CollectionSettings::from_source(Some(source.into()));
        settings.display_name = "  ".into();
        settings.entry_name = " {fields.title} ".into();
        let content: serde_json::Value = serde_json::from_str(&settings.content()).expect("json");
        assert_eq!(content["custom"], 1);
        assert_eq!(content.get("displayName"), None);
        assert_eq!(content["entryName"], "{fields.title}");
    }

    #[test]
    fn sorts_by_label_or_plain_fields() {
        let values: Vec<_> = CollectionSettings::sort_fields(&collection())
            .into_iter()
            .map(|option| (option.value, option.label))
            .collect();
        assert_eq!(
            values,
            [
                ("label".to_string(), "Entry label".to_string()),
                ("fields.title".to_string(), "Title".to_string()),
                ("fields.date".to_string(), "date".to_string())
            ]
        );
        assert_eq!(CollectionSettings::title(&collection()), "Posts settings");
    }

    #[test]
    fn orders_collections() {
        let entries: Vec<ContentEntry> = ["a", "b", "c"]
            .iter()
            .map(|name| ContentEntry {
                name: name.to_string(),
                ..ContentEntry::default()
            })
            .collect();
        let mut order =
            CollectionOrder::from_source(Some(r#"{"version":0,"other":true}"#.into()), &entries);
        order.move_item(0, -1);
        order.move_item(2, 1);
        assert_eq!(order.order, ["a", "b", "c"]);
        order.move_item(2, -1);
        assert_eq!(order.order, ["a", "c", "b"]);
        let content: serde_json::Value = serde_json::from_str(&order.content()).expect("json");
        assert_eq!(content["other"], true);
        assert_eq!(content["collections"]["order"], json!(["a", "c", "b"]));
        assert_eq!(order.label("a"), "a");
    }
}
