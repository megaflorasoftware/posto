//! Data files (JSON, YAML, TOML) holding collection entries, ported from
//! `packages/core/src/project/dataDocument.ts`.
//!
//! Edits go through the same documents as frontmatter, so comments, formatting
//! and the digits of large numbers survive in everything that isn't edited.

use crate::document::EditableDoc;
pub use crate::document::{DocumentFormat, SetOptions};
use crate::js::scalar_string;
use crate::types::{Collection, EntryType, PathSegment};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEntryLocator {
    pub id: String,
    /// Path from the document root to the entry object.
    pub path: Vec<PathSegment>,
}

#[derive(Clone, Debug)]
pub struct ParsedDataDocument {
    pub doc: EditableDoc,
    pub error: Option<String>,
    /// The file's last line has no line break.
    is_open: bool,
}

impl ParsedDataDocument {
    pub(crate) fn of(doc: EditableDoc, is_open: bool) -> Self {
        Self {
            error: doc.error().map(str::to_string),
            doc,
            is_open,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_open
    }

    /// The document's value as it stands; `None` when parsing failed.
    pub fn current_value(&self) -> Option<Value> {
        self.error.is_none().then(|| self.doc.to_value())
    }
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Entry id/slug, coerced from a primitive. Objects/arrays aren't valid ids.
pub(super) fn entry_id(item: &Map<String, Value>) -> Option<String> {
    let id = match item.get("id") {
        Some(Value::Null) | None => item.get("slug"),
        some => some,
    };
    match id? {
        Value::String(text) if text.is_empty() => None,
        Value::String(text) => Some(text.clone()),
        number @ Value::Number(_) => Some(scalar_string(number)),
        _ => None,
    }
}

pub fn data_document_format(path: &str) -> Option<DocumentFormat> {
    let ext = path.rsplit('.').next()?.to_lowercase();
    match ext.as_str() {
        "json" => Some(DocumentFormat::Json),
        "yaml" | "yml" => Some(DocumentFormat::Yaml),
        "toml" => Some(DocumentFormat::Toml),
        _ => None,
    }
}

pub fn parse_data_document(source: &str, format: DocumentFormat) -> ParsedDataDocument {
    let is_open = !source.is_empty() && !source.ends_with('\n');
    ParsedDataDocument::of(EditableDoc::parse(source, format), is_open)
}

/// Entry objects accepted by Astro's file loader: a root array with id/slug,
/// a root record keyed by id, plus a single nested array (useful for TOML
/// array-of-tables paired with a custom parser).
pub fn data_document_entries(parsed: &ParsedDataDocument) -> Vec<DataEntryLocator> {
    let Some(value) = parsed.current_value() else {
        return Vec::new();
    };
    let locator = |id: String, path: Vec<PathSegment>| DataEntryLocator { id, path };
    match &value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let id = entry_id(item.as_object()?)?;
                Some(locator(id, vec![PathSegment::Index(index)]))
            })
            .collect(),
        Value::Object(map) => {
            let arrays: Vec<(&String, &Vec<Value>)> = map
                .iter()
                .filter_map(|(key, item)| item.as_array().map(|items| (key, items)))
                .collect();
            if let [(key, items)] = arrays.as_slice() {
                let nested: Vec<DataEntryLocator> = items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        let id = entry_id(item.as_object()?)?;
                        Some(locator(
                            id,
                            vec![PathSegment::Key((*key).clone()), PathSegment::Index(index)],
                        ))
                    })
                    .collect();
                if !nested.is_empty() {
                    return nested;
                }
            }
            map.iter()
                .filter(|(id, item)| id.as_str() != "$schema" && is_record(item))
                .map(|(id, _)| locator(id.clone(), vec![PathSegment::Key(id.clone())]))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The list that has a document's entries: all of it, or the only list in a map
/// without records of its own, as TOML can't have a list at the top.
fn entry_list(root: &Value) -> Option<(Vec<PathSegment>, &Vec<Value>)> {
    let map = match root {
        Value::Array(items) => return Some((Vec::new(), items)),
        root => root.as_object()?,
    };
    let mut lists = map.iter().filter(|(_, value)| value.is_array());
    let (Some((key, Value::Array(items))), None) = (lists.next(), lists.next()) else {
        return None;
    };
    let mut others = map.iter().filter(|(key, _)| *key != "$schema");
    let has_records = others.any(|(_, value)| is_record(value));
    (!has_records).then(|| (vec![key.as_str().into()], items))
}

/// Whether the entries of a document are records in a list that don't all have
/// an ID of their own, so that only their place tells them apart. `None` for an
/// empty list, which doesn't say.
pub fn goes_by_place(parsed: &ParsedDataDocument) -> Option<bool> {
    let root = parsed.current_value()?;
    let Some((_, items)) = entry_list(&root) else {
        return Some(false);
    };
    if items.is_empty() {
        return None;
    }
    let records = items.iter().filter(|item| is_record(item)).count();
    let entries = data_document_entries(parsed);
    let ids: HashSet<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
    Some(ids.len() < records)
}

/// Every record of a document's list, by its place counted from 1.
pub(crate) fn positional_entries(parsed: &ParsedDataDocument) -> Vec<DataEntryLocator> {
    let root = parsed.current_value().unwrap_or_default();
    let Some((list, items)) = entry_list(&root) else {
        return Vec::new();
    };
    let records = items.iter().enumerate().filter(|(_, item)| is_record(item));
    records
        .map(|(index, _)| DataEntryLocator {
            id: (index + 1).to_string(),
            path: [&list[..], &[PathSegment::Index(index)]].concat(),
        })
        .collect()
}

pub fn is_positional(collection: &Collection) -> bool {
    let data_file = collection.data_file.as_ref();
    data_file.is_some_and(|file| file.positional == Some(true))
}

/// A collection's entries in its document, or all of the document when the
/// collection is that one file, such as a site's settings.
pub fn collection_entries(
    collection: &Collection,
    parsed: &ParsedDataDocument,
) -> Vec<DataEntryLocator> {
    if is_positional(collection) {
        return positional_entries(parsed);
    }
    if collection.kind != EntryType::File {
        return data_document_entries(parsed);
    }
    let name = collection.path.rsplit('/').next().unwrap_or_default();
    let entry = DataEntryLocator {
        id: name.to_string(),
        path: Vec::new(),
    };
    let is_entry = parsed
        .current_value()
        .is_some_and(|value| is_record(&value));
    is_entry.then_some(entry).into_iter().collect()
}

pub fn data_entry_values(
    parsed: &ParsedDataDocument,
    locator: &DataEntryLocator,
) -> Option<Map<String, Value>> {
    match parsed.doc.get(&locator.path)? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

pub fn set_data_value(
    parsed: &mut ParsedDataDocument,
    path: &[PathSegment],
    value: &Value,
    options: SetOptions,
) {
    parsed.doc.set(path, value, options);
}

pub fn delete_data_value(parsed: &mut ParsedDataDocument, path: &[PathSegment]) {
    parsed.doc.delete(path);
}

pub fn append_data_list_item(parsed: &mut ParsedDataDocument, path: &[PathSegment], value: &Value) {
    parsed.doc.push(path, value);
}

pub fn remove_data_list_item(parsed: &mut ParsedDataDocument, path: &[PathSegment], index: usize) {
    parsed.doc.remove_item(path, index);
}

pub fn move_data_list_item(
    parsed: &mut ParsedDataDocument,
    path: &[PathSegment],
    from: usize,
    to: usize,
) {
    parsed.doc.move_item(path, from, to);
}

/// The document's text, which ends as the file did: with a line break, or
/// without.
pub fn serialize_data_document(parsed: &ParsedDataDocument) -> String {
    let mut text = match &parsed.doc {
        EditableDoc::Yaml(doc) => doc.to_yaml(),
        doc => doc.source().to_string(),
    };
    if !parsed.is_open {
        return text;
    }
    let end = text.strip_suffix('\n');
    let end = end.map(|text| text.strip_suffix('\r').unwrap_or(text));
    if let Some(end) = end {
        // It can be a part of the last value.
        let same = EditableDoc::parse(end, parsed.doc.format());
        if same.error() == parsed.doc.error() && same.to_value() == parsed.doc.to_value() {
            text.truncate(end.len());
        }
    }
    text
}

pub fn remove_data_entry(parsed: &mut ParsedDataDocument, locator: &DataEntryLocator) {
    parsed.doc.delete(&locator.path);
}

/// `String(value.id ?? value.slug)`.
fn new_entry_id(value: &Map<String, Value>) -> String {
    match value
        .get("id")
        .filter(|id| !id.is_null())
        .or_else(|| value.get("slug"))
    {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Array(items)) => items
            .iter()
            .map(scalar_string)
            .collect::<Vec<_>>()
            .join(","),
        Some(scalar) => scalar_string(scalar),
    }
}

/// Adds an entry to a [positional](crate::types::DataFile::positional) list.
pub fn append_positional_entry(
    parsed: &mut ParsedDataDocument,
    value: &Map<String, Value>,
) -> Option<DataEntryLocator> {
    let root = parsed.current_value()?;
    let (list, items) = entry_list(&root)?;
    append_data_list_item(parsed, &list, &Value::Object(value.clone()));
    Some(DataEntryLocator {
        id: (items.len() + 1).to_string(),
        path: [&list[..], &[PathSegment::Index(items.len())]].concat(),
    })
}

/// Adds an entry where the document keeps them and returns where it went.
/// Unlike the TypeScript, which reads a copy of a YAML document's nested list
/// and so points at the item before the new one, the locator always names
/// the new entry.
pub fn append_data_entry(
    parsed: &mut ParsedDataDocument,
    value: &Map<String, Value>,
) -> Option<DataEntryLocator> {
    let entries = data_document_entries(parsed);
    let document_value = parsed.current_value()?;
    let id = new_entry_id(value);
    let entry = Value::Object(value.clone());
    if let Value::Array(items) = &document_value {
        let index = items.len();
        append_data_list_item(parsed, &[], &entry);
        return Some(DataEntryLocator {
            id,
            path: vec![PathSegment::Index(index)],
        });
    }
    let Value::Object(map) = &document_value else {
        return None;
    };
    let arrays: Vec<(&String, &Vec<Value>)> = map
        .iter()
        .filter_map(|(key, item)| item.as_array().map(|items| (key, items)))
        .collect();
    let nested = entries.iter().any(|entry| {
        matches!(
            entry.path.as_slice(),
            [PathSegment::Key(_), PathSegment::Index(_), ..]
        )
    });
    if let ([(key, items)], true) = (arrays.as_slice(), nested) {
        let key = (*key).clone();
        let index = items.len();
        append_data_list_item(parsed, &[PathSegment::Key(key.clone())], &entry);
        return Some(DataEntryLocator {
            id,
            path: vec![PathSegment::Key(key), PathSegment::Index(index)],
        });
    }
    set_data_value(
        parsed,
        &[PathSegment::Key(id.clone())],
        &entry,
        SetOptions::default(),
    );
    Some(DataEntryLocator {
        path: vec![PathSegment::Key(id.clone())],
        id,
    })
}
